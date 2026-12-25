//! The names of the processes in front of a terminal, as the user typed them.

use std::path::Path;

/// Programs that run others: `npm` is a script that `node` runs.
const RUNNERS: [&str; 10] = ["node", "bun", "deno", "python", "ruby", "perl", "sh", "bash", "zsh", "env"];

/// When the system does not say the name of a process that is there.
const UNKNOWN: &str = "A program";

/// The name of the first process of `group`, or of another one if it ended (`true | cat`). `None`
/// when the group has none.
pub(crate) fn name_of_group(group: libc::pid_t) -> Option<String> {
    let mut pids = processes(group);
    pids.sort_by_key(|pid| *pid != group);
    let named = pids.iter().find_map(|pid| name_of_command(&arguments(*pid)?));
    named.or_else(|| (!pids.is_empty()).then(|| UNKNOWN.to_owned()))
}

/// What to call a command: the name of its program, or of the script it runs. A program may have
/// changed its arguments to a title, as `npm run dev` does.
fn name_of_command(arguments: &[String]) -> Option<String> {
    let first = arguments.first()?.trim_start_matches('-');
    // A path may have spaces; a title starts with the name.
    let program = if first.starts_with('/') { first } else { first.split_whitespace().next()? };
    let name = file_name(program)?;
    let is_runner = RUNNERS.contains(&name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.'));
    // `node server.js` is `node`.
    let script = arguments
        .get(1)
        .filter(|script| is_runner && script.contains('/') && Path::new(script).extension().is_none())
        .and_then(|script| file_name(script));
    script.or(Some(name)).map(str::to_owned)
}

fn file_name(path: &str) -> Option<&str> {
    Path::new(path).file_name()?.to_str()
}

#[cfg(target_os = "macos")]
fn processes(group: libc::pid_t) -> Vec<libc::pid_t> {
    let mut pids = vec![0; 64];
    let size = libc::c_int::try_from(size_of_val(pids.as_slice())).unwrap_or(0);
    // SAFETY: the buffer has `size` bytes.
    unsafe { libc::proc_listpgrppids(group, pids.as_mut_ptr().cast(), size) };
    pids.retain(|pid| *pid > 0);
    pids
}

/// The arguments of a process of this user, as `ps` shows them.
#[cfg(target_os = "macos")]
fn arguments(pid: libc::pid_t) -> Option<Vec<String>> {
    // Room for the longest command there can be.
    let mut buffer = vec![0_u8; 1 << 20];
    let mut size = buffer.len();
    let mut name = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    // SAFETY: `name` has 3 numbers and the buffer `size` bytes; nothing is set.
    let read = unsafe {
        libc::sysctl(name.as_mut_ptr(), 3, buffer.as_mut_ptr().cast(), &raw mut size, std::ptr::null_mut(), 0)
    };
    if read != 0 {
        return None;
    }
    // How many arguments, the path of the program, zeros, and the arguments with a zero each.
    let (count, rest) = buffer.get(..size)?.split_first_chunk::<4>()?;
    let count = usize::try_from(i32::from_ne_bytes(*count)).ok()?;
    let after_path = &rest[rest.iter().position(|byte| *byte == 0)?..];
    let first = after_path.iter().position(|byte| *byte != 0)?;
    let arguments = after_path[first..].split(|byte| *byte == 0).take(count);
    Some(arguments.map(|argument| String::from_utf8_lossy(argument).into_owned()).collect())
}

#[cfg(not(target_os = "macos"))]
fn processes(group: libc::pid_t) -> Vec<libc::pid_t> {
    vec![group]
}

#[cfg(not(target_os = "macos"))]
fn arguments(pid: libc::pid_t) -> Option<Vec<String>> {
    let command = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let command = command.strip_suffix(&[0]).unwrap_or(&command);
    Some(command.split(|byte| *byte == 0).map(|argument| String::from_utf8_lossy(argument).into_owned()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hu46_ca5_a_command_is_called_as_it_was_typed() {
        let name = |arguments: &[&str]| {
            name_of_command(&arguments.iter().map(|argument| (*argument).to_owned()).collect::<Vec<_>>())
        };
        for (arguments, expected) in [
            (&["npm run dev", ""][..], "npm"),
            (&["node", "/opt/homebrew/bin/npm", "run", "dev"], "npm"),
            (&["/usr/bin/python3.12", "/usr/local/bin/aider"], "aider"),
            (&["node", "./server.js"], "node"),
            (&["/Applications/My App/bin/tool", "x"], "tool"),
            (&["vim", "/etc/hosts"], "vim"),
            (&["-zsh"], "zsh"),
            (&["bash", "-c", "ls"], "bash"),
        ] {
            assert_eq!(name(arguments).as_deref(), Some(expected), "{arguments:?}");
        }
        assert_eq!(name(&[]), None);
        assert_eq!(name(&[""]), None);
    }
}
