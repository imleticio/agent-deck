//! Starts the shell asked for its `PATH` with `posix_spawn`. `std`'s `Command` would have to fork to
//! put it in a session of its own, and a fork of a process with other threads may crash before it
//! gets to the shell: macOS runs its own code in the child first, and a lock that another thread
//! held stays held there.

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::{CString, OsStr, OsString, c_char, c_int, c_short};
    use std::fs::File;
    use std::io::{Error, ErrorKind, Result};
    use std::mem::MaybeUninit;
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::path::Path;
    use std::ptr;

    // Of <spawn.h>, since macOS 10.15; the `libc` crate does not have them.
    const POSIX_SPAWN_SETSID: c_int = 0x0400;
    unsafe extern "C" {
        fn posix_spawn_file_actions_addchdir_np(
            actions: *mut libc::posix_spawn_file_actions_t,
            path: *const c_char,
        ) -> c_int;
    }

    pub struct Shell {
        pid: libc::pid_t,
        waited: bool,
    }

    impl Shell {
        /// Starts `shell` with these arguments, the first one being its name, in `folder` and in a
        /// session of its own: it cannot touch the terminal this process may have, and all it
        /// starts can be found by it. It gets no other file of this process and no signal ignored
        /// nor blocked. Also gives what it writes.
        pub fn start(
            shell: &OsStr,
            arguments: &[&OsStr],
            folder: Option<&Path>,
        ) -> Result<(Self, File)> {
            let shell = text(shell.to_owned())?;
            let arguments = Texts::new(arguments.iter().map(|&argument| argument.to_owned()))?;
            let environment = Texts::new(std::env::vars_os().map(|(mut name, value)| {
                name.push("=");
                name.push(value);
                name
            }))?;
            let (output, input) = std::io::pipe()?;
            let mut files = Files::new()?;
            files.open(0, libc::O_RDONLY)?;
            files.duplicate(input.as_raw_fd(), 1)?;
            files.open(2, libc::O_WRONLY)?;
            if let Some(folder) = folder {
                files.enter(folder)?;
            }
            let attributes = Attributes::new()?;
            let mut pid = 0;
            // SAFETY: every pointer is to something of this function, which ends after the call,
            // and both lists end in a null.
            check(unsafe {
                libc::posix_spawnp(
                    &raw mut pid,
                    shell.as_ptr(),
                    &raw const files.0,
                    &raw const attributes.0,
                    arguments.pointers.as_ptr(),
                    environment.pointers.as_ptr(),
                )
            })?;
            Ok((Self { pid, waited: false }, OwnedFd::from(output).into()))
        }

        pub fn pid(&self) -> libc::pid_t {
            self.pid
        }

        /// Whether it has ended. Once it says so, its number may be another process's.
        pub fn ended(&mut self) -> bool {
            self.wait_with(libc::WNOHANG)
        }

        pub fn wait(&mut self) {
            self.wait_with(0);
        }

        fn wait_with(&mut self, options: c_int) -> bool {
            while !self.waited {
                // SAFETY: a child of this process that has not been waited for.
                match unsafe { libc::waitpid(self.pid, ptr::null_mut(), options) } {
                    0 => return false,
                    -1 if Error::last_os_error().kind() == ErrorKind::Interrupted => {}
                    // It ended, or it is not there to wait for.
                    _ => self.waited = true,
                }
            }
            true
        }
    }

    fn text(text: OsString) -> Result<CString> {
        Ok(CString::new(text.into_vec())?)
    }

    /// These functions return the error instead of leaving it in `errno`.
    fn check(error: c_int) -> Result<()> {
        match error {
            0 => Ok(()),
            error => Err(Error::from_raw_os_error(error)),
        }
    }

    /// A list of strings as C takes it.
    struct Texts {
        /// What `pointers` points to.
        _texts: Vec<CString>,
        pointers: Vec<*mut c_char>,
    }

    impl Texts {
        fn new(texts: impl Iterator<Item = OsString>) -> Result<Self> {
            let texts = texts.map(text).collect::<Result<Vec<_>>>()?;
            let pointers = texts.iter().map(|text| text.as_ptr().cast_mut());
            Ok(Self {
                pointers: pointers.chain([ptr::null_mut()]).collect(),
                _texts: texts,
            })
        }
    }

    /// What the child does with its files, in this order.
    struct Files(libc::posix_spawn_file_actions_t);

    impl Files {
        fn new() -> Result<Self> {
            let mut files = ptr::null_mut();
            // SAFETY: it initializes what it is given.
            check(unsafe { libc::posix_spawn_file_actions_init(&raw mut files) })?;
            Ok(Self(files))
        }

        fn open(&mut self, file: c_int, how: c_int) -> Result<()> {
            // SAFETY: initialized, and the path is copied.
            check(unsafe {
                libc::posix_spawn_file_actions_addopen(
                    &raw mut self.0,
                    file,
                    c"/dev/null".as_ptr(),
                    how,
                    0,
                )
            })
        }

        fn duplicate(&mut self, from: c_int, to: c_int) -> Result<()> {
            // SAFETY: initialized.
            check(unsafe { libc::posix_spawn_file_actions_adddup2(&raw mut self.0, from, to) })
        }

        fn enter(&mut self, folder: &Path) -> Result<()> {
            let folder = CString::new(folder.as_os_str().as_bytes())?;
            // SAFETY: initialized, and the path is copied.
            check(unsafe { posix_spawn_file_actions_addchdir_np(&raw mut self.0, folder.as_ptr()) })
        }
    }

    impl Drop for Files {
        fn drop(&mut self) {
            // SAFETY: initialized, and not used again.
            unsafe { libc::posix_spawn_file_actions_destroy(&raw mut self.0) };
        }
    }

    struct Attributes(libc::posix_spawnattr_t);

    impl Attributes {
        fn new() -> Result<Self> {
            let mut attributes = ptr::null_mut();
            // SAFETY: it initializes what it is given.
            check(unsafe { libc::posix_spawnattr_init(&raw mut attributes) })?;
            let mut attributes = Self(attributes);
            let flags = POSIX_SPAWN_SETSID
                | libc::POSIX_SPAWN_CLOEXEC_DEFAULT
                | libc::POSIX_SPAWN_SETSIGDEF
                | libc::POSIX_SPAWN_SETSIGMASK;
            let mut all = MaybeUninit::uninit();
            let mut none = MaybeUninit::uninit();
            // SAFETY: both sets are initialized before they are read, and so are the attributes.
            unsafe {
                libc::sigfillset(all.as_mut_ptr());
                libc::sigemptyset(none.as_mut_ptr());
                let attributes = &raw mut attributes.0;
                check(libc::posix_spawnattr_setsigdefault(
                    attributes,
                    all.as_ptr(),
                ))?;
                check(libc::posix_spawnattr_setsigmask(attributes, none.as_ptr()))?;
                check(libc::posix_spawnattr_setflags(attributes, flags as c_short))?;
            }
            Ok(attributes)
        }
    }

    impl Drop for Attributes {
        fn drop(&mut self) {
            // SAFETY: initialized, and not used again.
            unsafe { libc::posix_spawnattr_destroy(&raw mut self.0) };
        }
    }
}

#[cfg(target_os = "macos")]
pub use macos::Shell;

/// Only a Mac app is opened from a bundle: elsewhere no shell is asked.
#[cfg(not(target_os = "macos"))]
pub enum Shell {}

#[cfg(not(target_os = "macos"))]
impl Shell {
    pub fn start(
        _: &std::ffi::OsStr,
        _: &[&std::ffi::OsStr],
        _: Option<&std::path::Path>,
    ) -> std::io::Result<(Self, std::fs::File)> {
        Err(std::io::ErrorKind::Unsupported.into())
    }

    pub fn pid(&self) -> libc::pid_t {
        match *self {}
    }

    pub fn ended(&mut self) -> bool {
        match *self {}
    }

    pub fn wait(&mut self) {
        match *self {}
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::ffi::OsStr;
    use std::io::{BufRead, BufReader};
    use std::os::fd::AsRawFd;

    use tempfile::tempdir;

    use super::Shell;

    #[test]
    fn ca3_the_shell_gets_its_name_a_session_a_folder_and_nothing_else() {
        let folder = tempdir().unwrap();
        let folder = folder.path().canonicalize().unwrap();
        // One that a child would get.
        let file = std::fs::File::open("/dev/null").unwrap();
        // SAFETY: a file that is open.
        let given = unsafe { libc::dup(file.as_raw_fd()) };
        let script = format!(
            "echo \"$0\"; pwd -P; echo \"$HOME\"
            (: <&{given}) 2>/dev/null && echo open || echo closed
            /bin/sh -c 'kill -PIPE $$; echo ignored' || echo default
            read line && echo input || echo no input
            echo lost >&2; exec sleep 300"
        );
        // Rust ignores that signal in this process.
        let arguments = ["-sh", "--noprofile", "-c", &script].map(OsStr::new);
        let (mut shell, output) =
            Shell::start(OsStr::new("/bin/sh"), &arguments, Some(&folder)).unwrap();

        let lines = BufReader::new(output).lines().take(6);
        let lines: Vec<String> = lines.map(Result::unwrap).collect();
        assert_eq!(
            lines,
            [
                "-sh",
                folder.to_str().unwrap(),
                &std::env::var("HOME").unwrap(),
                "closed",
                "default",
                "no input"
            ]
        );
        assert!(!shell.ended());
        // SAFETY: plain calls with numbers; it has not been waited for.
        unsafe {
            assert_eq!(libc::getsid(shell.pid()), shell.pid());
            libc::kill(shell.pid(), libc::SIGKILL);
            libc::close(given);
        }
        shell.wait();
        assert!(shell.ended());
    }

    #[test]
    fn ca4_a_shell_that_is_not_there_does_not_start() {
        let shell = Shell::start(OsStr::new("/no/such/shell"), &[], None);
        let error = shell.err().unwrap();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        assert!(Shell::start(OsStr::new("a\0b"), &[], None).is_err());
    }
}
