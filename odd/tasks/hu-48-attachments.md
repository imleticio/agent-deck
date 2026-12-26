# HU #48: point at files and attach images

Issue #48 is the specification. Branch `feat/hu-48-attachments`, over `a53e07d` (main plus the motion work not committed there). Delivery: `ask-on-risk`.
Runner: `CARGO_INCREMENTAL=0 cargo test -p <crate> --test <file>`. No push, PR or install without the user's OK.

## Specs

- **S1** CA5 to CA8 of the issue (images). First: it is what the user asked for.
- **S3** (L6, over CA6 and CA7) An image over 5 MB is made to fit. In a thread the images are whole, over the bubble, as in T3 Code. A click makes one large.
- **S2** CA1 to CA4 and the `@` part of CA8 (files).

## Tasks

- T1 (S1) images: core, message field, bubble. Inline. Done: see its commit.
- T3 (S3) compression, look and viewer. Inline. Done: see its commit.
- T2 (S2) files with `@`. Inline.

## Log

- **L1** (2026-12-25, the user, verbatim): "puede ser que talo no este aceptando imagnesn en su chat ?"; then "claro" to "¿Arranco con el #48?".
- Checked with Claude Code 2.1.358: `stream-json` takes base64 image blocks; 1 and 10 images of 4.9 MB in one message are accepted.
- The images are in `<data_dir>/attachments/<thread>/<message>/`, found by the message's id: no migration, since `feat/side-panel` has 013.
- **L2** (2026-12-25, the user, verbatim): "che , me gustaria que integrasemos ahora en talo lo que es la posibilidad de agregar imagen al chat, por que actualemente no podemos hacerlo, solo podemos mandar imagen,". Assumption: the last word stands for "text".
- L3 (2026-12-25) T1 done. `cargo test -p talo-core -p talo-app`: all pass. Not checked by hand in the app.
- L4 (2026-12-25) `origin/main` (19139a0, the side panel) merged here. The side chat shares the field's view: it does not attach pasted images. A file dropped with the panel over the chat uncovers it. `cargo test --workspace`: 1026 pass, 7 ignored, 1 failed (`s11_the_card_comes_out...`, it does not wait for the changes to be read; alone it passes 3 of 3). Clippy is clean.
- **L5** (2026-12-25, the user, verbatim): "dale", to installing it on this Mac.
- **L6** (2026-12-25, the user, verbatim, the last with an image of T3 Code): "no me deja subir la captura dice que tiene un pero de 5mb y solo hice una captura del escritorio"; "no me gusta como se ve cuando se madnan las fotos, lo mismo que si le doy a la foto no se hace grande"; "quiero algo mas como se ve en t3code". Their first image got to the real Claude, which described it.
- L7 (2026-12-25) T3 done. `cargo test --workspace` passes whole. Seen drawn by the headless renderer: the field, the message and the viewer.
