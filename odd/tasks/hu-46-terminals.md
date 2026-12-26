# HU 46: several terminals per thread

Objective: a resizable panel under the chat with up to 4 split terminals per thread. Branch `feat/hu-46-terminals`, worktree `~/.t3/worktrees/terminal/talo-terminals`, over `local/cleanup-and-images` + `feat/hu-48-attachments` (what is installed). Delivery: `ask-on-risk`.
Runner: `CARGO_INCREMENTAL=0 cargo test -p <crate> --test <file>` with `CARGO_TARGET_DIR` of `talo-side-panel` (little disk); whole suite `cargo test --workspace`. UI copy and docs in English.

## Specs

- **S1 (CA1) – Abrir y ocultar.** Dado un hilo abierto, cuando presiono `Cmd+J` o el botón de terminal del encabezado, entonces aparece el panel con el foco en su terminal, iniciada en la carpeta del hilo (`$HOME` si no tiene). La misma acción lo oculta y los procesos siguen corriendo. Al volver a un hilo se ven sus mismas terminales y divisiones.
- **S2 (CA2) – Redimensionar.** Dado el panel visible, cuando arrastro la franja de 6 px de su borde superior, entonces su altura cambia entre 180 px y el 75 % de la ventana (280 px al inicio) y `stty size` muestra las filas nuevas. La altura se conserva mientras la app está abierta.
- **S3 (CA3) – Título y botones.** Cada terminal muestra como título el nombre de su programa (`zsh`) o el que el programa fije con OSC 0/2, y el panel ofrece los botones `Split right`, `New terminal` y `Close terminal`, con esos textos como tooltip. Actúan sobre la terminal con foco, marcada con un borde de 1 px del color de acento cuando hay más de una.
- **S4 (CA4) – Dividir.** Dada una terminal con foco, `Cmd+D` abre otra a su derecha y `Cmd+N` otra debajo, ambas en la carpeta del hilo y con el foco en la nueva. El separador se arrastra para repartir el espacio. Fuera de una terminal con foco, `Cmd+N` sigue creando un hilo.
- **S5 (CA5) – Cerrar.** Dada una terminal con foco, `Cmd+W` la cierra, la vecina ocupa el espacio y recibe el foco. Al cerrar la última se oculta el panel, y `Cmd+J` abre una nueva. Si hay un programa en primer plano, aparece antes `Close terminal?` con `"npm" is still running and will be stopped.` y los botones `Cancel` y `Close`.
- **S6 (CA6) – Shell terminada.** Cuando la shell termina con código 0, su última pantalla queda visible con el texto `Shell exited with code 0` y un botón `Restart`, que abre otra shell en el mismo lugar. Si no pudo iniciar, se ve el error y también `Restart`. No se reinicia sola.
- **S7 (CA7) – Límite.** Dado un hilo con 4 terminales, cuando intento abrir otra, entonces no se crea y se muestra `This thread already has 4 terminals`. Los botones de crear se muestran deshabilitados.
- **S8 (CA8) – Hilos independientes.** Dadas terminales en dos hilos, lo que escribo llega solo a la terminal con foco, y las ocultas siguen recibiendo su salida.

Examples:

```text
# CA4 y CA5
Cmd+J        → [ zsh ]
Cmd+D        → [ zsh | zsh* ]          (* con foco)
Cmd+N        → a la derecha, zsh arriba y zsh* abajo
Cmd+W        → [ zsh | zsh* ]

# CA5: `npm run dev` corriendo en la terminal con foco
Cmd+W → "Close terminal?" / "npm" is still running and will be stopped.
Cancel → sigue corriendo

# CA6
exit 3 → "Shell exited with code 3"  [Restart]

# CA2: 280 px → 420 px
stty size    antes: 14 120    después: 22 120
(los valores exactos dependen de la fuente)
```

Out of scope:

- Conservar terminales al cerrar la app (#3). Hasta entonces, terminan con ella.
- Ejecutar un agente en una terminal como hilo (#4).
- Selección, pegado y mouse (#45).
- Mover terminales al panel derecho o entre hilos, y arrastrarlas para reordenar.
- Pestañas y diseños guardados entre arranques.

## Tasks

- [x] T1 (S3, S5, S6) talo-terminal: exit code, title, program in front, shared fonts. Inline. cd4dfce
- [x] T2 (S1-S8) talo-app: panel with splits, height, buttons, shortcuts, questions. Inline. 47e5fed
- [x] T3 READMEs, whole suite, memory measured. 47e5fed
- [x] T4 (S7) The notice stays once the keys are let go (review). Inline. 4942270

## Log

- L1 (2026-12-25, user, verbatim): "me gustaria hacer la #46 y la #4". #4 goes after, in its own document: it needs the exit code of this one.
- Decisions: Cmd+N comes through the menu bar, so `NewConversation` and `ToggleDiff` are turned into splits when a terminal under the chat has the keyboard; a click on `New Thread` in the menu never is. The panel remembers its active terminal, because a click on one of its buttons takes the keyboard away. The buttons are only on the active terminal. The 280 px are of the whole panel (before, of the terminal alone).
- Evidence: talo-terminal whole; talo-app `tests/terminals.rs` 13 (CA1 to CA8). Whole suite: four binaries at a time, 22 that start a fake `claude` or `gh` ran out of time; one at a time they pass, but `side_panel` S12, which counted on more than 280 px and was corrected. Seen in pictures without a window (one, four, question). Memory without GPU: 8 MB, 16 with one terminal, 22 with four.
- By hand, pending: the real window (Cmd+N of the menu bar, dragging the edge, `stty size`).
- Risk: item 3 for the exit event of talo-terminal (`PtyEvent::Closed` has a code), used only in this workspace; covered by its tests.
- Native review (user, 2026-12-25: "Revisar este cambio"): lineage review-93e2b74e95a5f9c6, resilience and reliability; one severe finding (S7), RED then fixed in 4942270; approved and acknowledged. Not blocking, still open: `kill` of a terminal happens on the UI thread; the reader waits without limit for a shell that closed its terminal but goes on. Esc after leaving a thread with the question open: goes with #4.
- Engram mirror: pending (its hook rejects writes: "server identity unconfirmed").
