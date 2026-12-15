# HU #1 — Spike: shell rendered with libghostty-vt in an iced window

Source of truth: https://github.com/imleticio/agent-deck/issues/1 (read the whole issue: context, examples, out of scope, technical notes, risks).
Throwaway spike under `spike/terminal-render/`; branch `feat/hu-01-terminal-render`.

## Specs

Each S# quotes the issue acceptance criterion verbatim.

- **S1** (CA1): **CA1 – Arranque.** Dado el spike compilado, cuando ejecuto `cargo run --release` en `spike/terminal-render/`, entonces se abre una ventana con el prompt de mi `$SHELL` en menos de 1 s y el cursor está en la posición correcta.
- **S2** (CA2): **CA2 – Entrada y salida.** Dada la ventana abierta, cuando escribo `echo hola` y presiono Enter, entonces se ve `hola` en la línea siguiente y aparece un prompt nuevo.
- **S3** (CA3): **CA3 – Teclado completo.** Dada la ventana abierta, cuando uso flechas, Tab, Ctrl+C, Ctrl+R, Ctrl+D y Option como Alt (por ejemplo, Option+B en zsh), entonces la shell recibe las mismas secuencias que en Ghostty. Usar el encoder de teclas de `libghostty-vt`, no uno propio.
- **S4** (CA4): **CA4 – Colores.** Dado un `printf` con colores ANSI de 16, 256 y truecolor (ver Ejemplos), entonces cada texto se ve con su color, y negrita, itálica y subrayado se distinguen.
- **S5** (CA5): **CA5 – Resize.** Cuando redimensiono la ventana, entonces el PTY recibe el tamaño nuevo (`stty size` muestra las filas y columnas nuevas) y el texto hace reflow sin artefactos ni líneas cortadas.
- **S6** (CA6): **CA6 – Pantalla completa.** Cuando ejecuto `vim`, `htop` y `claude`, entonces se dibujan bien (alternate screen) y, al salir, vuelve el contenido anterior de la pantalla.
- **S7** (CA7): **CA7 – Unicode.** Cuando ejecuto `echo "ñ á 漢字 🚀"`, entonces los caracteres CJK y los emoji ocupan dos celdas y el cursor queda alineado.
- **S8** (CA8): **CA8 – Scrollback.** Dado `seq 1 5000`, cuando hago scroll con la rueda o el trackpad, entonces llego hasta la línea `1`, y al escribir algo la vista vuelve al final.
- **S9** (CA9): **CA9 – HiDPI.** En una pantalla Retina el texto se ve nítido (escala 2x) y no borroso.
- **S10** (CA10): **CA10 – Error de shell.** Dado `SHELL=/no/existe`, cuando abro el spike, entonces la ventana muestra `No se pudo iniciar la shell: /no/existe: No such file or directory` y la app no crashea.
- **S11** (CA11): **CA11 – Rendimiento.** Dado `cat` de un archivo de 10 MB, entonces la ventana sigue respondiendo (se puede mover y redimensionar) y el comando termina en menos de 3 s. En idle no se redibuja: CPU < 2 %.
- **S12** (CA12): **CA12 – Config de Ghostty como base.** La terminal toma `font-family`, `font-size`, `background`, `foreground`, `cursor-color`, `cursor-text`, `selection-background`, `selection-foreground` y `palette` de la config de Ghostty. Lee los archivos en el mismo orden que Ghostty en macOS: primero `~/.config/ghostty/config` (o `config.ghostty`) y después `~/Library/Application Support/com.mitchellh.ghostty/config` (o `config.ghostty`). **El último que define una clave gana.** Con mi config actual, el resultado es `JetBrainsMono NFM Regular` a 14 pt con fondo `#090909` (ver Ejemplos).
- **S13** (CA13): **CA13 – Overrides propios.** Una clave en `~/.config/agent-deck/config.toml`, en la sección `[terminal]`, gana sobre la de Ghostty. Por ejemplo, `font-size = 16` → 16 pt, y el resto de las claves sigue viniendo de Ghostty.
- **S14** (CA14): **CA14 – Paridad con Ghostty.** Los valores efectivos coinciden con los que muestra `ghostty +show-config` para esas mismas claves. `cargo run --release -- --print-config` imprime los valores efectivos y de qué archivo salió cada uno.
- **S15** (CA15): **CA15 – Config ausente o inválida.** Sin ningún archivo de Ghostty, se usan valores por defecto (fuente monoespaciada del sistema, 13 pt) sin error. Un valor inválido (por ejemplo, `font-size = abc`) muestra el aviso `Valor inválido en <archivo>:<línea>: font-size = abc` y usa el valor por defecto de esa clave. Las claves que no se soportan se ignoran en silencio.

## Tasks

- [x] T1 — S1, S2, S10: crate scaffold, PTY + libghostty-vt emulation, wgpu/iced cell renderer to an offscreen texture, basic text I/O, shell-start error. Route: gentle-ai-worker. Commit: 380bb1f
- [x] T2 — S3, S4, S7: keyboard encoding via libghostty-vt encoder (Option as Alt), SGR colors/attributes (16/256/truecolor, bold/italic/underline), wide chars. Route: gentle-ai-worker. Commit: 5bb35f3
- [x] T3 — S5, S6, S8, S9: resize + reflow + PTY size, alternate screen, scrollback with wheel/trackpad, HiDPI. Route: gentle-ai-worker. Commit: d7f76bf
- [x] T4 — S12–S15: Ghostty config loader (order + precedence), agent-deck overrides, `--print-config`, invalid/missing config. Route: gentle-ai-worker. Commit: fad9566
- [x] T5 — S11: performance (10 MB cat, idle CPU), `spike/terminal-render/NOTAS.md` with findings, versions, measurements. Route: gentle-ai-worker. Commit: 5da0a94

## Log

- **L1** (user, verbatim): "puedes arrancar con la 1"
- **L2** (decision, from user-approved HU update): Ghostty config is the base; `~/.config/agent-deck/config.toml` `[terminal]` only overrides keys. Shaders are HU #2, out of scope here.
- **L3** (environment): rustc 1.98.1, macOS SDK 26.2, no `zig` installed; `$SHELL=/bin/zsh`.
- **L4** (evidence, decision): `libghostty-vt` 0.2.2 (`libghostty-vt-sys`) builds Ghostty from source with `zig` → fails here. `ghostty-vt` 0.9.0+ghostty-vt.1.0.1 builds without Zig: `ghostty-vt-sys` downloads the pinned official prebuilt release and checks its sha256 (`cargo build` OK in /tmp/agent-deck-probe). Use `ghostty-vt` 0.9.0, pinned exactly (`=0.9.0`). The two crates cannot coexist (both `links = "ghostty-vt"`).
- **L5** (evidence, T1): `cargo test` 5/5 headless tests pass (S1 prompt < 1 s + cursor, S2 `echo hola`, S10 exact error); release binary launches 3 s without panic, also with `SHELL=/no/existe`. Visual check of the window still manual. glyphon 0.10 needs wgpu 28 vs iced 0.14 on wgpu 27 → uses `cryoglyph` (iced's glyphon fork). Slice: T1 commit is ~1,223 authored lines (one unit; over the ~400 guideline because the wgpu renderer setup is indivisible). Native assess: medium, review not due. Risk: none (throwaway spike, no existing code touched; note `ghostty-vt-sys` downloads a pinned sha256-checked prebuilt at build time).
- **L6** (evidence, T2, commit 5bb35f3): `cargo test` 15/15 (headless 5, keyboard 7, screen 3); release launch 3 s without panic. TERM stays `xterm-256color` (`infocmp xterm-ghostty` exits 1 here). Option is always Alt (no config key). Not handled: underline color, faint, strikethrough, IME. Visual check still manual. ~680 authored lines (key-code table + tests). Risk: none.
- **L7** (evidence, T3, commit d7f76bf): `cargo test` 23/23; release launch 3 s without panic. Scrollback cap is 10,500 lines (libghostty prunes whole pages; < 40 cols keeps < 10,000). Wheel does not reach mouse-tracking apps nor alternate scroll (mode 1007) — not required by S6/S8. Scroll direction under natural scrolling: manual check. ~405 authored lines. Risk: none.
- **L8** (evidence, T4, commit fad9566): `cargo test` 40/40; `--print-config` on the real home equals `ghostty +show-config` (1.2.3) for the 9 keys (264 lines, identical diff). Order from Ghostty source `Config.loadDefaultFiles`: XDG `config`, `config.ghostty`, then App Support (wins); bundled docs are outdated. `font-family` is a list (first wins), as in Ghostty. `JetBrainsMono NFM` is not installed on this Mac → spike falls back to Menlo; Ghostty uses its built-in JetBrains Mono. Invalid value resets to default (spec), Ghostty keeps the previous one. Default font-size changed 14→13 pt (S15), test updated. ~640 authored lines. Risk: none.
- **L9** (evidence, T5, commit 5da0a94): writer reports 44/44 tests; 10 MB cat 7.45 s → ~80 ms (release), idle CPU ≈ 0 %; adds `TERMINAL_RENDER_RUN` env var and NOTAS.md. Risk: item 4 (cross-thread OutputQueue with a scheduled wake-up flag). Native assess: high, review due; native review consent declined for this candidate. Independent verifier launched.
- **L10** (verification, T5): independent verifier — S11 met (`perf` release: 10 MB in 95 ms, slowest update 0.56 ms); concurrency risk: no loss/duplication/reorder, no missed wake-up, `Closed` only after all bytes (hand review of `pty.rs` push/take under one Mutex + scratch stress test with 20,000 racing pushes). Advisory: `.lock().unwrap()` would cascade a panic on poisoning. Verifier saw `s7_*` fail only under a stripped locale env; parent re-run `cargo test` in the normal env: 44/44 pass (the S7 test depends on a UTF-8 locale). HU #1 tasks complete; manual visual checks listed in `spike/terminal-render/NOTAS.md`.
- **L11** (user, verbatim): "limpia la cache"
