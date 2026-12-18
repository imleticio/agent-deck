# HU #12 — Terminal de libghostty-vt como crate reutilizable (talo-terminal)

Source of truth: https://github.com/imleticio/agent-deck/issues/12 (read the whole issue: context, examples, out of scope, technical notes, risks).
New crate `crates/talo-terminal/` in the root workspace; the spike `spike/terminal-render/` stays untouched; branch `feat/hu-12-talo-terminal`.

## Specs

Each S# quotes the issue acceptance criterion verbatim.

- **S1** (CA1): **CA1 – Crate en el workspace.** `crates/talo-terminal` es miembro del workspace raíz. `cargo build -p talo-terminal` y `cargo clippy -p talo-terminal --all-targets -- -D warnings` pasan sin warnings.
- **S2** (CA2): **CA2 – Widget reutilizable.** El crate expone una API pública para crear una sesión y un widget de iced que la dibuja (por ejemplo, `TerminalSession::spawn(options)` y `terminal_view(&session)`). El widget ocupa el espacio que le da su contenedor y redimensiona el PTY a ese tamaño, no al de la ventana.
- **S3** (CA3): **CA3 – Directorio de trabajo.** `options` acepta `cwd`. Con `cwd = ~/dev/api`, `pwd` en la terminal imprime `/Users/<usuario>/dev/api`. Con un `cwd` que no existe, el widget muestra `El directorio no existe: <ruta>` y la app no crashea.
- **S4** (CA4): **CA4 – Paridad con el spike.** `cargo run -p talo-terminal --example standalone` abre una ventana con una sola terminal que cumple los CA1 a CA15 de HU #1: teclado, colores, resize, pantalla completa, unicode, scrollback, HiDPI, error de shell, rendimiento y config de Ghostty. La config sigue leyendo los overrides de `~/.config/agent-deck/config.toml` (`[terminal]`).
- **S5** (CA5): **CA5 – Varias terminales.** `cargo run -p talo-terminal --example two-panes` muestra dos terminales lado a lado, cada una con su propio PTY. Lo que escribo en una no aparece en la otra, el foco cambia con un clic y cada una tiene su propio tamaño.
- **S6** (CA6): **CA6 – Tests.** Los tests headless del spike (`config`, `headless`, `keyboard`, `perf`, `resize`, `screen`, `viewport`) están portados a `crates/talo-terminal/tests` y pasan con `cargo test -p talo-terminal`. Hay tests nuevos para CA3 (cwd válido e inválido) y CA5 (dos sesiones independientes).

## Tasks

- [x] T1 — S1, S2, S6: crate `crates/talo-terminal` in the root workspace; port the "Conservar" parts of the spike (`spike/terminal-render/NOTAS.md` › Recomendaciones para el MVP) and its headless tests; public API: session + iced widget sized by its container. Route: gentle-ai-worker. Commit: 910c656, 128685f
- [x] T2 — S3, S6: `cwd` option with the exact error `El directorio no existe: <ruta>`, tests. Route: gentle-ai-worker. Commit: (pending)
- [ ] T3 — S4: `--example standalone` with parity to HU #1. Route: gentle-ai-worker. Commit: (pending)
- [ ] T4 — S5, S6: `--example two-panes`, independent sessions + test. Route: gentle-ai-worker. Commit: (pending)

## Log

- **L1** (user, verbatim): "ya lo mergee y ahora que hacemos ?"
- **L2** (decision, user chose): "Esqueleto de la app nativa (recomendado)" — split into #12 (talo-terminal) and #13 (talo-app); start with #12.
- **L3** (decision, T1): public API = `TerminalSession::spawn(SessionOptions { shell, args, cols, rows, config }) -> (TerminalSession, Task<Event>)`, `terminal_view(&session) -> Element<Event>`, `TerminalSession::update(Event)`; `Event { id: SessionId, kind }` routes each message to its session, so sessions coexist. The widget reports its bounds + scale on each frame where they changed (`RedrawRequested`), and the session resizes grid and PTY to them (`grid_size`), not to the window. The renderer writes the display scale into a per-session atomic the widget reads; `Rescaled` also sets it. `cwd` is left for T2.
- **L4** (decision, T1): iced keeps one shader `Pipeline` per renderer shared by every widget of that type, so the spike's single offscreen texture would be clobbered by a second terminal. `TermPipeline` now keeps shaders/pipelines shared and a per-session `Instance` (offscreen texture, glyph atlas, text renderer, row cache, quads), dropped in `trim` when not drawn that frame. Each session builds its own `Fonts` (FontSystem) and atlas; sharing them is the issue's open risk, to be measured with T4 (CA5). Offscreen texture + `BLIT_SHADER` pass kept (hook for #2).
- **L5** (decision, T1): the spike's `s14_binary_print_config_prints_and_exits_without_a_window` and `s15_binary_warns_on_stderr_and_prints_the_default` run the spike binary (`CARGO_BIN_EXE_terminal-render`); T1 ships only a library, so they move to T3 (`--example standalone` with `--print-config`). The other 42 config/headless/keyboard/perf/resize/screen/viewport tests are ported unchanged except imports (`terminal_render::` → `talo_terminal::`, `app::{grid_size, Wheel}` → `widget::`).
- **L6** (evidence, T1): `cargo test -p talo-terminal` 43/43 (42 ported + 1 new `widget` test: RED "the widget reports its size" → GREEN). Clippy `-D warnings` needed 3 fixes in ported code (collapsible `if` in `pty.rs`, doc list `+` and a no-op `f32` cast in `render.rs`). Smoke run (scratch app, two terminals in a 1000-pt window with a 200-pt spacer): both sessions resized to 51×32 for their 400×500-pt panes at scale 2, no panic; visual rendering not checked (no screenshot). Spike untouched and builds alone; `cargo test -p talo-core` 49 pass.
- **L7** (decision, T2): `SessionOptions.cwd: Option<PathBuf>`. `None` keeps the spike's behavior: the shell starts in `$HOME` (portable-pty's default). A leading `~` (`~` or `~/…`) is expanded to `$HOME`, as in the issue's `~/dev/api` example; `~user` is not expanded, nor `~` when `$HOME` is unset. A cwd that is not a directory (missing, or a file) does not start the shell and shows exactly `El directorio no existe: <ruta>` with the path as given (unexpanded); the check is ours because portable-pty silently falls back to `$HOME` for a non-directory cwd. Expansion and check live in `Session::start_in`; `Pty::spawn_in` sets the cwd, `Pty::spawn`/`Session::start_with_config` delegate with `None`.
- **L8** (evidence, T2): RED: `tests/cwd.rs` 3/3 failed (valid cwd printed `/Users/leonel`; missing cwd rows were `""`), `tests/cwd_home.rs` failed (`~/dev/api` printed `$HOME`). GREEN: 3/3 and 1/1. PRESERVE: `s3_no_cwd_starts_in_home_as_before` passes. `cargo test -p talo-terminal` 48/48; clippy `-D warnings` clean. `cwd_home` is its own test binary because it sets `HOME` (temp dir) for the process.
