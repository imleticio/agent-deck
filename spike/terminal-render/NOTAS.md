# Notas del spike HU #1 — terminal con libghostty-vt en iced

Resultado: **el spike funciona**. `$SHELL` en un PTY, emulado por libghostty-vt y dibujado por un renderer propio sobre el `wgpu` de iced, pasa los 44 tests headless (`cargo test`). Lo visual queda para la revisión manual (ver abajo).

## Versiones

| Pieza | Versión | Nota |
|---|---|---|
| `ghostty-vt` / `ghostty-vt-sys` | `=0.9.0` (+ghostty-vt.1.0.1) | Fijada exacta: la API no es estable. |
| `iced` | 0.14.0 (`iced_wgpu` 0.14.0, `iced_winit` 0.14.1) | Features: `wgpu`, `advanced`, `crisp`, `thread-pool`. |
| `wgpu` | 27.0.1 | El de iced 0.14. |
| `cryoglyph` | 0.1.0 (`cosmic-text` 0.15.0) | Fork de glyphon que mantiene iced. |
| `portable-pty` | 0.9.0 | |
| `winit` | 0.30.13 | |
| Toolchain | rustc 1.98.1, macOS SDK 26.2, sin `zig` | |

## Decisiones y evidencia

- **Zig / prebuilt.** `libghostty-vt` 0.2.2 compila Ghostty desde fuente con `zig` y falla sin Zig. `ghostty-vt` 0.9.0 descarga el release oficial precompilado fijado y verifica su sha256: compila sin Zig. Los dos crates no pueden convivir (`links = "ghostty-vt"`). Riesgo: el build necesita red la primera vez.
- **cryoglyph en vez de glyphon.** glyphon 0.10+ usa wgpu 28; iced 0.14 usa wgpu 27 y los tipos no coinciden. cryoglyph es el mismo atlas sobre wgpu 27 y dibuja con el device de iced en nuestra textura offscreen.
- **Render state.** `Term::sync` lee solo las filas que libghostty marca como sucias; el renderer solo vuelve a hacer shaping de las filas cuya `version` cambió (o donde se movió el cursor).
- **Teclado.** Se usa el encoder de libghostty-vt (`Encoder::set_options_from_terminal`) con Option siempre como Alt (no hay clave de config). Ojo: `set_options_from_terminal` resetea option-as-alt, hay que setearlo después.
- **TERM.** Queda `xterm-256color`: `infocmp xterm-ghostty` falla fuera de Ghostty.app. Sus key caps coinciden con lo que emite el encoder en cada modo.
- **Scrollback.** Por líneas, no por bytes (el default de 10 MB guarda solo ~3.700 líneas a 300 columnas). libghostty poda páginas enteras, así que el tope es 10.500 líneas para conservar ≥ 10.000 entre 40 y 300 columnas (a 20 columnas quedan ~9.400).
- **Orden de config.** Sacado del código de Ghostty (`Config.loadDefaultFiles`): XDG `config`, `config.ghostty`, después App Support `config`, `config.ghostty`; el último gana. La documentación incluida en Ghostty está desactualizada. `--print-config` coincide con `ghostty +show-config` (1.2.3) en las 9 claves.
- **Diferencias con Ghostty (a propósito, por spec).** Un valor inválido vuelve al default (S15); Ghostty conserva el valor anterior. `font-family` es una lista y gana la primera, como en Ghostty. Default 13 pt (S15).
- **Fuentes.** La familia se resuelve por nombre o por PostScript name ("JetBrainsMono NFM Regular"). Si no está instalada cae a Menlo; Ghostty usa su JetBrains Mono embebida (en esta Mac `JetBrainsMono NFM` no está instalada, así que el spike muestra Menlo). Fallback de glifos: cosmic-text (PingFang para CJK, Apple Color Emoji); cada celda no ASCII tiene su propio buffer en su celda para que los anchos de la fuente de fallback no corran la grilla.

## Rendimiento (S11)

**Problema medido.** En macOS cada `read` del PTY devuelve ~1 KiB: el `cat` de 10 MB (13,3 MB en base64) son 13.021 lecturas. El camino original hacía un mensaje de iced, un `sync` de la grilla y un clon completo de la grilla por lectura:

| Medición (headless, 120×40) | debug | release |
|---|---|---|
| Camino original, un sync por lectura | 29,6 s | 7,45 s |
| `feed` de los 13,3 MB (libghostty) | — | 12–24 ms |
| `sync` por lectura de 1 KiB (13.021 syncs) | — | 4,97 s |
| `sync` cada 64 KiB | — | 80 ms |

El parser es rápido; lo caro era sincronizar la grilla miles de veces.

**Arreglo.** `pty::OutputQueue`: el hilo lector acumula los bytes y despierta a la app solo si no hay un aviso pendiente. La app toma hasta `OUTPUT_BUDGET` (1 MiB) por update, hace un solo `sync` y un solo clon, y si queda más se re-agenda con `Task::done` para que iced procese eventos de ventana y dibuje entre medio. El cierre de la shell llega recién después de todos los bytes.

**Resultados.**

- Test `tests/perf.rs` (`s11_cat_of_10_mb_…`), mismo camino que la app: 76 ms en debug (32 avisos, update más lento 2,6 ms), 82 ms en release (171 avisos, update más lento 0,57 ms). Cotas del test, seguras para CI: total < 3 s, cada update < 50 ms.
- Ventana (binario release, comando con `TERMINAL_RENDER_RUN`): `time cat` = **0,085–0,088 s**. Proceso completo (arranque + zsh login + cat + vaciar la cola + salir) 0,63–0,64 s contra 0,47 s de arranque + `exit` solo, o sea ~0,17 s para mostrar los 10 MB.
- Idle (binario release, 8 s después del arranque, `top -l 13 -s 1`): CPU máximo 0,6 %, el resto 0,0 %; 0,02 s de CPU en 12 s (~0,2 %), 0 idle wakeups. No hay timer de redibujo ni parpadeo de cursor. Test `s11_idle_session_…`: en 1 s de idle no hay avisos ni filas releídas.

Cómo reproducir:

```sh
cargo test --test perf -- --nocapture          # imprime "S11: 10 MB cat in …"
D=$(mktemp -d); head -c 10000000 /dev/urandom | base64 > $D/big.txt
TERMINAL_RENDER_RUN="{ time cat $D/big.txt; } 2> $D/time.txt; exit" \
  /usr/bin/time -p target/release/terminal-render; cat $D/time.txt
target/release/terminal-render & sleep 8; top -l 13 -s 1 -pid $! -stats pid,cpu,idlew,time
```

`TERMINAL_RENDER_RUN` escribe ese comando en la shell al arrancar; es solo para mediciones.

Nota: el `base64` de macOS no corta líneas: el archivo es una sola línea de 13,3 MB que hace soft-wrap.

## Qué no se hizo / limitaciones

- Color de subrayado, faint, tachado, IME.
- La rueda no llega a apps con mouse tracking ni a alternate scroll (modo 1007); S6/S8 no lo piden.
- El renderer rearma todos los quads de fondo y subrayado en cada frame y, durante un flood, hace shaping de todas las filas por frame. Alcanza con las mediciones de arriba, pero es lo primero a optimizar con ventanas grandes.
- No se ató el redibujo al refresco de pantalla: durante un flood iced puede redibujar después de cada update (no medido por frame).

## Verificación manual pendiente (por CA)

- CA1: ventana con el prompt de `$SHELL` en < 1 s, cursor en su lugar.
- CA2: `echo hola` en la ventana.
- CA3: flechas, Tab, Ctrl+C/R/D, Option+B en zsh, comparado con Ghostty.
- CA4: el `printf` de colores; negrita/itálica/subrayado distinguibles.
- CA5: `stty size` antes y después de agrandar; reflow sin artefactos.
- CA6: `vim`, `htop`, `claude`; al salir vuelve la pantalla anterior.
- CA7: `echo "ñ á 漢字 🚀"`, anchos y cursor alineado.
- CA8: `seq 1 5000`, rueda y trackpad hasta `1`; dirección con natural scrolling; al teclear vuelve al final.
- CA9: nitidez en Retina (2x).
- CA10: `SHELL=/no/existe cargo run --release` muestra el mensaje.
- CA11: mover y redimensionar la ventana durante `time cat /tmp/big.txt`.
- CA12–CA14: fuente y colores con la config real (`JetBrainsMono NFM` no instalada aquí: se ve Menlo).

## Recomendaciones para el MVP

- **Conservar:** `config.rs` (parser y orden de Ghostty, con sus tests), `Term`/`Session` (render state + filas sucias), `OutputQueue` con presupuesto por update, el encoder de teclas de libghostty y la tabla de `keys.rs`, el shaping por segmentos con caché por `version` de fila.
- **Cambiar:** atar el `sync` y el redibujo al refresco de pantalla (un sync por frame, no por update); cachear los quads por fila como los glifos; evitar el clon completo de la grilla por update (filas en `Arc` o diff por fila); embeber una fuente por defecto como Ghostty; instalar o embeber el terminfo `xterm-ghostty`.
- **Puntos de enganche para HU #2 (shaders):** la grilla ya se dibuja en una textura offscreen (`TermPipeline::ensure_offscreen`, `render.rs`) y se presenta con un pase final (`BLIT_SHADER` + `TermPrimitive::draw`). El post-proceso reemplaza ese fragment shader; para shaders animados va a hacer falta un pedido de redibujo por frame solo mientras el shader esté activo, para no romper el idle de S11.
