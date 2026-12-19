# HU #20 — The haze chat background in the native app (haze)

Source of truth: https://github.com/imleticio/agent-deck/issues/20 (read the whole issue: context, examples, out of scope).
Talo's chat background (Settings, haze in the chat, sidebar glow, translucent composer) for `crates/talo-app/`; branch `feat/hu-20-haze` (from `main` 184a597).

## Specs

Each S# quotes the issue acceptance criterion verbatim.

- **S1** (CA1): **CA1 – Pantalla Settings.** Clic en `Settings` (barra lateral, desplegada o plegada) muestra la pantalla Settings dentro de la tarjeta central, con la sección de fondo de chat de `settings-page.tsx`: mismos títulos, textos y controles (en inglés, como Talo). `Chat`, `New chat` o una conversación vuelven al chat. `Settings` queda resaltado mientras está abierta.
- **S2** (CA2): **CA2 – Elegir y quitar la imagen.** El botón para elegir imagen abre el selector de archivos del sistema, filtrado a imágenes (`png`, `jpg`, `jpeg`, `webp`, `gif`). La imagen se copia con `Core::save_chat_background` a `<data_dir>/backgrounds/`. El botón para quitarla deja la app sin fondo. Settings muestra una vista previa como `gradient-blur-preview` de Talo.
- **S3** (CA3): **CA3 – Opciones.** Igual que `use-chat-background.ts`:
  - alcance `empty` (sólo chats vacíos) o `all` (todos), por defecto `all`;
  - opacidad en chat vacío, de 0 a 70, por defecto 24;
  - opacidad en chat con mensajes, de 0 a 70, por defecto 14.
  Se cambian con los mismos controles que Talo.
- **S4** (CA4): **CA4 – Persistencia.** La preferencia (`imagePath`, `scope`, `emptyOpacity` y `sessionOpacity`) se guarda en `<data_dir>/preferences.json` y se lee al arrancar. Un archivo ausente o inválido usa los valores por defecto sin error. Si la imagen guardada ya no existe, no hay fondo y Settings muestra `The saved background image could not be found.`.
- **S5** (CA5): **CA5 – Haze en el chat.** Con una imagen elegida, la tarjeta central reproduce las reglas de `index.css`:
  - **Imagen:** `cover`, posición `center calc(50% - clamp(48px, 14vh, 180px))`, `saturate(1.6) brightness(1.3)`, con la opacidad de chat vacío.
  - **Fundido hacia abajo:** la máscara `--gradient-blur-mask`, con las capas suaves (blur 7 px) y fuertes (blur 18 px) y sus máscaras.
  - **Overlay:** las líneas horizontales de 1 px cada 3 px y el degradado `--gradient-blur-overlay`.
  - **Con mensajes:** `brightness(0.95)`, la opacidad de chat con mensajes y el degradado de `.chat-page[data-has-transcript]`. Con alcance `empty` no hay imagen.
- **S6** (CA6): **CA6 – Haze alrededor.** Con imagen:
  - La barra lateral muestra el brillo desenfocado de `.talo-sidebar[data-has-haze]::before`: blur de 80 px, sus tres máscaras radiales y `opacity: min(0.42, vacío × 1.25)`.
  - El campo de texto usa el fondo translúcido de `.haze-pane .chat-composer`: `background` al 18 % en oscuro y borde `foreground` al 16 %.
  - El saludo y `what’s next.` usan los colores de `.haze-pane .chat-welcome-*`. Recortar el texto con la imagen (`background-clip: text`) es opcional: si iced no lo permite, se usa el degradado de 98 % a 65 % de `foreground`.
- **S7** (CA7): **CA7 – Rendimiento y errores.**
  - El desenfoque, la saturación y las máscaras se calculan una vez por imagen y tamaño, fuera del hilo de la UI, nunca en cada frame. En reposo la app no redibuja.
  - Una imagen que no se puede leer muestra `Could not load the background image: <error>` y no cambia la preferencia.
  - Hay tests por `App::update` y funciones públicas para CA1 a CA4, la decisión de capas y opacidades de CA5 y CA6, y los errores.

## Tasks

- [x] T1 — S1, S2, S3, S4, S7: Settings screen with the chat-background section, image pick/save/remove, options, preferences.json persistence and errors. Route: gentle-ai-worker. Commit: (pending)
- [ ] T2 — S5, S7: haze image pipeline (precomputed off the UI thread) and the central-card layers. Route: gentle-ai-worker. Commit: (pending)
- [ ] T3 — S6, S7: sidebar glow, translucent composer, welcome colors; captures vs reference. Route: gentle-ai-worker. Commit: (pending)

## Log

- **L1** (user, verbatim): "se puede poner lo del haze que teniamos en talo ?"
- **L2** (user choice): "Settings con sección Fondo de chat (recomendado)"
- **L3** (evidence): Talo stores the preference in WebKit localStorage key `talo.chat-background` with defaults imagePath null, scope 'all', emptyOpacity 24, sessionOpacity 14, max 70 (`use-chat-background.ts`); the reference Tauri captures show it with the rocket image.
- **L4** (decision, T1): after Talo's `settings-page.tsx` and `use-chat-background.ts`.
  - **Screen:** `Screen::{Chat, Settings}` (`App::screen()`). `Message::OpenSettings` comes from the sidebar's `Settings`, folded or unfolded, which is highlighted while Settings is open. `Chat` is highlighted otherwise. Three things go back to the chat: the unfolded `Chat` (new `Message::ShowChat`, which keeps the open conversation or draft), `New chat`, and a conversation. The folded chat icon still sends `NewConversation`. The terminal panel is hidden while Settings is open.
  - **Page:** `Appearance` / `Make Talo feel at home on your desktop.`, then Talo's `Haze background` card. The card has `Choose image` (`Adding image…` while busy) and, with an image, `Remove image`, the `Show in chat` select (`Before and during conversations`, `Only before messages`), `Empty chat intensity` / `Conversation intensity` with `<intensity>%` (Talo's `round(opacity / 70 × 100)`), `Preview` with `Show conversation` / `Show empty chat`, and the `Empty chat preview` / `Conversation preview` box (176 pt, `rounded-xl`). Settings' message shows below in `destructive`. Talo's `Translucent window` and `About Talo` sections are **omitted**: the native glass has no toggle, and there is no runtime info.
  - **Controls:** iced `pick_list` for the select, and `slider(0..=70)` with step 1 (the HTML range default). All are styled from the palette (`styles::{settings_card, outline, select, select_menu, range, preview}`).
  - **Preview:** for now the plain image (iced `image`, `Cover`, radius `xl`) at the shown opacity / 100. With scope `empty` and `Show conversation`, there is no image (Talo's `[data-background-scope='empty'][data-session-empty='false']`). T2 replaces this layer with the haze; the hook is `App::background_image()`, the saved path unless it was not found.
  - **Persistence:** `talo_app::background`, holding `Preference { image_path, scope, empty_opacity, session_opacity }` and `Scope::{All, Empty}`. `load(data_dir)` follows Talo's `readPreference`: a missing or unparsable file, or JSON that is not an object, gives the defaults. Per field, a missing value or a value of the wrong type gives the default. Opacities are `clamp_opacity` = round(clamp(0, 70)). `save` writes one line with the issue's key order to `preferences.json.tmp`, then renames it over `preferences.json`. It runs synchronously in `update` on every change (a file of about 150 bytes, ordered writes). The file is read once, in `App::start`, when `Core` opened. Nothing is written until the first change. A write failure keeps the change in memory and shows Talo's `Background changed, but the preference could not be saved.`.
  - **Image:** `Choose image` opens `rfd::AsyncFileDialog` with the filter `Images` (`png`, `jpg`, `jpeg`, `gif`, `webp`). `BackgroundPicked(Some(path))` first decodes the file with `image::ImageReader` (format guessed from content) on a `std::thread` with a oneshot, off the UI thread, then calls `Core::save_chat_background`. Any error from either step becomes `Could not load the background image: <error>` and the preference is not touched. Talo shows talo-core's message without the prefix; using the issue's prefix for both was my choice. If the saved image is missing at startup, `background_image()` returns `None` and Settings shows `The saved background image could not be found.`. The stored path stays in the file until another image is chosen or the image is removed. Removing does not delete the copied file (Talo does not either).
  - **Dependencies:** iced gets the `image-without-codecs` feature (its image widget, needed by T2 too). There is a direct `image = 0.25` with only `png`, `jpeg`, `gif`, `webp` (no other codecs, no rayon). `serde_json` moved from dev-dependencies to dependencies. Before this, Cargo.lock had no `image` crate. This adds `image` 0.25.10, `kamadak-exif`, `moxcms`, `mutate_once`, `pxfm`, plus newer `gif`, `png`, `zune-core` and `zune-jpeg` versions next to resvg's.
- **L5** (evidence, T1):
  - **Tests:** RED against a stub (new messages ignored, `background_image()` always `None`, `background::load` returning the defaults): `tests/settings.rs` failed 9 of 11. The 2 that passed are the ones whose expected state is the defaults. GREEN: 11 of 11. They cover navigation, including folded; the defaults with no file written; pick → stored under `backgrounds/` with byte-exact `preferences.json` → scope and opacity changes → restart reads them; invalid files (`not json`, an array, `null`, a string, empty) left as they were; wrong-typed fields; clamping (120.4 → 70, -3 → 0, 12.5 → 13); slider messages over 70; intensity and labels; a missing saved image; an unreadable image (truncated PNG, text as `.jpg`, a missing file) with no file or `backgrounds/` created; remove and a cancelled pick; the preview toggle; and a read-only data dir → `NOT_SAVED`, then cleared by the next write. All 15 test binaries pass, and clippy `-D warnings` is clean.
  - **Smoke run:** `TALO_DATA_DIR=target/ui-smoke/settings-data`, with a `preferences.json` pointing at a copy of `talo-tauri-initial.png`. A synthetic click on `Settings`, then `screencapture -R`. During the run, `Choose image` was used in that window: the native picker opened and a 25 MB rocket PNG was copied to `settings-data/backgrounds/haze-…-88007.png`, and `preferences.json` was rewritten with it. This was not done by the worker's script. The capture is `target/ui-smoke/settings.png`. It shows `Settings` highlighted, the card with every control, `34%` / `20%`, and the rocket in the preview.
  - **Seen on screen:** iced blends the image's opacity in linear space, so 24 % looks much stronger than in CSS (as L8 of HU #15 found for colors). T2's precomputed haze has to account for this.
