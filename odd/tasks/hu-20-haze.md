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

- [x] T1 — S1, S2, S3, S4, S7: Settings screen with the chat-background section, image pick/save/remove, options, preferences.json persistence and errors. Route: gentle-ai-worker. Commit: 54fcb31
- [x] T2 — S5, S7: haze image pipeline (precomputed off the UI thread) and the central-card layers. Route: gentle-ai-worker. Commit: 0c18b2d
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
- **L6** (decision, T2): review follow-ups and the haze, after Talo's `index.css` (`.gradient-blur-background`, `> span`, `-soft`, `-strong`, `::after`, `.haze-pane[data-session-empty='false'] > …`, `.gradient-blur-preview > …`, `.chat-page[data-has-transcript]::before`) and `gradient-blur-background.tsx`.
  - **R3-sync-write-per-tick:** a slider tick (`EmptyOpacity`/`SessionOpacity`) only changes the state. The slider's `on_release` (new `Message::OpacityReleased`) writes it. Every write (scope, image, remove, release) runs on its own thread (`off_thread`, a std thread plus a oneshot, also used for decoding and rendering). Only one runs at a time: a change during a write is written right after it (`saving`/`save_again`, `Message::PreferenceSaved(bool)`). A failed write shows `NOT_SAVED`; the next successful one clears it.
  - **R3-readonly-test-root:** `background::Writer` (a fn pointer, default `background::save`) is injectable with `App::with_preference_writer`. The failure test uses a writer that fails, and `background::save` on a path that is a regular file is tested directly. No permission bits are involved.
  - **Pipeline** (`talo_app::haze`, pure):
    - `render(source, key)` builds one opaque RGBA image at the box's physical size, in sRGB, as browsers do. Per pixel, in order: the `cover`ed image (bilinear; a much larger image is first reduced with `imageops::thumbnail`); the soft copy (blur 7 px × scale) under `soft_mask`; the strong copy (18 px) under `strong_mask`; `overlay` (`background` 0 → 12 → 48 → 78 %); the scanline (`background` 18 %, 1 CSS px every 3); `filter` = the Filter Effects `saturate(1.6)` matrix then `brightness(1.3|0.95)`, clamped after each; then over `background` with alpha `mask(t) × opacity`; then, with `transcript`, the `.chat-page[data-has-transcript]::before` gradient (dark 48/32/12 %, light 68/46/18 %).
    - The image is opaque, so iced's linear-space blending, the T1 risk, never applies.
    - The blur is three box blurs approximating a Gaussian (CSS `blur(σ)`), computed on a copy reduced by ⌊σ/3⌋ and sampled back bilinearly, so the strong blur is cheap.
    - Approximations: edges are extended, not faded to transparent as CSS's filter does, and the strip the offset leaves uncovered at the bottom repeats the image's last row. Both are under the ≤4 % part of the mask.
    - The card's `14vh` uses the window's content height, computed as the card plus its 8 + 12 px margins and its borders. The preview uses Talo's preview numbers (offset 24 px, blurs 2 and 5 px).
  - **Decisions:**
    - `haze::layer(preference, has_image, session_empty, transcript)`: none without an image or with scope `empty` in a session; otherwise the session or empty variant with its opacity.
    - `session_empty` is Talo's: a draft, or a conversation with no messages and nothing running. So a conversation shows the empty variant until its messages load, as in Talo.
    - `transcript` is on only on the chat screen in a session. Behind Settings the haze stays, as in Talo where it lives in the `haze-pane`, but without the transcript gradient.
    - The preview uses `!preview_conversation` as its session flag and never the transcript gradient.
  - **Key and cache:**
    - `haze::Key` is the image path, target (`Card`/`Preview`), exact physical size, scale in hundredths, layer, `background` and the dark flag. I keyed on the exact size, not a size rounded to 32 px, so the 1-px scanlines stay pixel-exact. Resizes are debounced instead.
    - After every `update`, `request_haze` does two things. If the image is not decoded yet, it decodes it once on its own thread, reduced to 4096 px on its longest side; a decode error shows `Could not load the background image: <error>` and is not retried. Then, for each wanted key that is neither cached nor pending, it starts a `HAZE_DEBOUNCE` (150 ms) timer.
    - When `HazeDue(key)` fires, it renders only if the key is still wanted, not cached, and no render of that target is running. When `HazeRendered` arrives, it asks again, so a size that changed during a render is rendered next.
    - Results are kept newest first, at most `HAZE_CACHE` = 4 (card empty/session, preview).
    - While the wanted haze renders, the view shows the last one of the same image, target and layer stretched (`ContentFit::Fill`), as during a resize.
    - The first smoke run, before the one-at-a-time rule, piled renders up: 700 % CPU and growing memory while sliders and resizes queued renders. Hence the per-target limit.
  - **View:**
    - The card is `stack![haze layer, content]`. The layer is padded by 1 px so the card's border stays visible, uses image radius `2xl − 1`, and has an iced `sensor` whose `on_resize` sends `CardResized` (logical size, only when it changes, no polling).
    - The Settings preview replaces T1's static image with the same layer (`PreviewResized`, radius `xl − 1`).
    - The scale factor comes from `window::scale_factor` when the window opens (`open_events` is now always subscribed; glass is still installed only with glass) and from `Rescaled` window events. Subscriptions add no timer, so the app does not redraw while idle.
  - **Build:** `[profile.dev.package.*] opt-level = 3` for the decoders only (`image`, `png`, `fdeflate`, `crc32fast`, `simd-adler32`, `zune-jpeg`, `zune-core`). Unoptimized, the 1470×989 PNG took about 4 s to decode. Each package still builds once; there is no extra profile.
    - A first version also optimized talo-app. I dropped that after the disk filled (`target/debug` reached 14 GB, then `cargo clean`), because it recompiles talo-app and all 16 of its test binaries with optimization.
    - Consequence: `render` is unoptimized in debug. A 1724×1356 card haze takes about 6 s there (measured from CPU samples below), off the UI thread. A release build would be far faster, but release is not built here.
  - **Not done here:** sidebar glow, translucent composer and welcome colors (T3).
- **L7** (evidence, T2):
  - **RED** against stubs (every `haze` function returning zero or `None`, the new `App` accessors returning `None`/0, the writer ignored): `tests/haze.rs` failed 13 of 13. `tests/settings.rs` failed 2 of 13: `s4_a_preference_that_cannot_be_written…` and `s4_dragging_a_slider_writes_the_preference_once_on_release`. `s4_save_fails_when_the_data_dir_is_a_regular_file` already passed, because `save` already fails there.
  - **GREEN:**
    - `haze` 14 of 14. They cover: mask, soft, strong, overlay and transcript stops; scanlines at 1× and 2×; the `14vh` clamp; filter values against the spec matrices within ±2/255; cover; blur (a flat field kept, energy kept, variance ≈ σ² ± 15 %, symmetric); a render of a flat image checked pixel by pixel against the formulas, including opacity 0 → exactly `background`, from 90 % down → `background`, the scanline row, and the session plus transcript; the layer decision; the key; card haze through `App::update` (draft → conversation → Settings → draft from cache → remove); scope `empty`; debounce (4 resizes → 1 render); one render at a time per target with the latest size next; the preview variants.
    - `settings` 13 of 13. T1's slider tests now send `OpacityReleased`.
    - One test-expectation fix during GREEN: strong mask at 39 % is 0.2292, not 0.2375 (my arithmetic in the test).
    - The whole `cargo test -p talo-app` passes (16 binaries), and clippy `-D warnings` is clean.
  - **Smoke run:** `TALO_DATA_DIR=target/ui-smoke/haze2-data`: `seed.sql` loaded after a first launch, `talo-tauri-initial.png` copied to `backgrounds/haze-rocket.png`, `preferences.json` written by me (all, 24, 14). The window was 1100×732 pt at 2×, captured with `screencapture -R`, and I clicked only `Extraer talo-core` in my own window.
    - `haze-empty.png`: the draft with the haze faded downwards over `background`.
    - `haze-session.png`: the conversation, with a much fainter haze, as CSS gives for 14 % plus the transcript gradient.
    - Compared with the Tauri references: the chosen image is itself a dark Talo screenshot, so its haze is subtle. Its text shows faintly at the top, under the full mask, as in CSS. The reference rocket captures were taken with another, bright image and unknown opacities.
    - With the rocket PNG at session 70 % (`haze3-data`, first build), the haze showed the rocket strongly, saturated, scanlined and faded towards the composer, close to `talo-tauri-dark-conversation.png`.
  - **CPU** (`ps -o %cpu`, 0.5 s samples, final build):
    - At launch: 0 for 2 s, about 100 % (one render thread) for about 6 s, then 0.
    - Opening the conversation: about 100 % for 4.5 s (the session render), then 0.
    - Idle afterwards: `ps` gave 0.0 six times over 12 s, and `top` gave 0.0 three times.
- **L8** (decision, T3 and review follow-ups of 0c18b2d):
  - **R4-stale-haze-fallback-excludes-opacity:** while the wanted haze renders, `shown_haze` falls back to the newest cached haze with the same target, image, session flag and transcript flag, whatever its opacity, so a slider drag never blanks the card or the preview. The sidebar glow falls back only at the same width (folding the sidebar must not stretch it). New accessors `card_haze_shown()` and `preview_haze_shown()`.
  - **R3-haze-failure-paths-unproved:**
    - A `HazeSource` for a path that is no longer the background image is now ignored: no error, the source is not replaced. This was the one behavior change.
    - Tests now cover the decode failure (the message once, nothing started afterwards), a failed render (`HazeRendered(_, None)` stays pending and is not retried), and `save_again` (three changes during a write → exactly one more write, with the final state).
  - **R3-pending-writes-lost-on-exit:** `main` sets `exit_on_close_request(false)`, and the app subscribes to `window::close_requests()` (`Message::CloseRequested`).
    - With nothing pending, it calls `iced::exit()` at once.
    - With a write running, it exits after `PreferenceSaved`.
    - With slider ticks not released yet (new `unsaved` flag), it writes them first.
    - Not handled: Cmd+Q from the app menu. Unchecked whether winit routes it through a close request.
  - **Debug render speed:** I left `[profile.dev.package.talo-app]` unoptimized. The talo-app artifacts are about 0.9 GB for 3 of its 18 crates (lib, bin, 16 test binaries). A different opt-level makes new artifacts for all of them next to the old ones (several GB with about 8 GB free) and rebuilds every test binary. A full-window haze still takes several seconds in debug.
  - **Sidebar glow** (`haze::Target::Sidebar`, `render_glow`):
    - Talo's `.talo-sidebar[data-has-haze]::before`. The image is at `auto 100%`, placed `18% center` in a 22rem (352 px) box as tall as the sidebar, then `blur(80px × scale)`.
    - Unlike the card, the blur has transparent edges, as CSS `filter` on an element does. A coverage plane is blurred too, and the color is un-premultiplied before the filter: `saturate(1.6) brightness(0.85)`.
    - Then × `glow_mask` (the three radial ellipses at their CSS positions, each 1 − d, combined source-over) × `glow_opacity` = min(0.42, empty × 1.25).
    - The sidebar shows the box's left `width` px.
    - Over the solid sidebar: composited over `sidebar` and opaque.
    - Over the glass: translucent, with each color solved so iced's linear-space blend over the glass tint gives the sRGB mix. That is exact over the tint, approximate where the desktop shows through.
    - It is drawn under the sidebar's contents (a `stack` with a sensor, `SidebarResized`). Its key always carries the empty opacity and exists whenever there is an image: Talo's `data-has-haze` is "there is an image", whatever the scope or the chat.
    - Not done: Talo's `.talo-titlebar::before`, since there is no custom title bar.
  - **Composer and welcome:** with a haze (`App::has_haze()` = an image is shown), the message field card is `background` at 18 % in dark, as `haze::linear_alpha(0.18)` = 1 − 0.82^2.2 ≈ 0.354 so iced's linear blending darkens the haze as much as CSS does, and 72 % in light. Its border is opaque `foreground` 16 % over `background`, its placeholder `foreground` 94 %, and the shadow is Talo's 0 18 36 at 38 %. There is no `backdrop-filter`, which iced lacks. The greeting is `foreground` 80 %; `what’s next.` is `foreground` at `welcome_accent_alpha()` = 0.815. Talo clips a 165deg gradient (98 % at 10 %, 65 % at 90 %) and the image to each letter; iced text has no gradient or image fill, so each letter takes the gradient's middle, as CA6 allows. Without an image, nothing changes.
- **L9** (evidence, T3):
  - **RED** against stubs (the `haze` glow functions returning 0, `linear_alpha` returning its input, the new App accessors returning `None`/`false`, `SidebarResized`/`CloseRequested` ignored, plus the existing stale-source behavior):
    - `tests/haze.rs`: 2 of 18 failed (`r4_while_a_new_opacity_renders_the_previous_haze_stays_shown`, `r3_a_late_decode_of_a_replaced_image_is_ignored`). The other new R3 tests pinned existing behavior and passed.
    - `tests/haze_around.rs`: 6 of 7 failed. `s6_no_haze_around_without_an_image_or_when_it_is_missing` passed, since the stubs already return "no haze".
    - `tests/settings.rs`: 3 of 17 failed (the three `r3_closing_the_window_…`). `r3_changes_during_a_write_are_written_once_right_after_it` already passed.
  - **GREEN:** `haze` 18 of 18, `haze_around` 7 of 7, `settings` 17 of 17. The whole `cargo test -p talo-app` passes (17 binaries), and clippy `-D warnings` is clean.
  - **One check during GREEN:** the glow test first expected the sidebar color at (220, 5) in a 400-px-tall box, where the second ellipse still reaches. It now uses a 1200-px box and (220, 0), outside all three ellipses.
  - **Smoke** (own data dirs under `target/ui-smoke`, `seed.sql`, `talo-tauri-initial.png`, my own `preferences.json`):
    - The window's close button exited the app within 1 s (`osascript` click on my window), and another instance exited with code 0 when its window was closed.
    - Idle CPU after the hazes rendered was 0.0 over 12 s in two runs.
    - Meanwhile, the instances were also being used by someone else: images were chosen, the opacities changed to 59/27, and the windows were moved between displays and Spaces.
  - **Captures — partial.** After a Space switch, a `screencapture -R` of my window's rectangle captured other, private screen content instead of the app. The parent deleted those files unopened, and screen captures were stopped for the rest of the task. So `haze-final-empty.png`, `haze-final-session.png`, `haze-final-settings.png` and the `docs/ui-reference/native-haze-*.png` copies were **not** produced. The glow over glass vs Solid, and the composer and welcome colors, were not checked on screen. The `docs/ui-reference/README.md` haze section lists the known differences and says the captures are missing.
- **L10** (closing, HU #20):
  - **S1** — T1, `tests/settings.rs` navigation.
  - **S2** — T1/T2: pick, save, remove, preview with the real haze (`tests/settings.rs`, `tests/haze.rs` preview).
  - **S3** — T1: scope, sliders 0–70, intensity.
  - **S4** — T1/T2/T3: `preferences.json` read/write, invalid/missing, clamping, missing image, writes on release, coalesced, flushed on close.
  - **S5** — T2: pipeline numbers and layer decisions (`tests/haze.rs`).
  - **S6** — T3: glow, composer, welcome (`tests/haze_around.rs`). Not verified on screen.
  - **S7** — off the UI thread and cached once per input set, no idle redraws (CPU samples), unreadable images, the tests above.
  - **Manual checks still open:**
    - the haze captures against the Tauri references, and the `native-haze-*.png` docs copies;
    - the glow over the glass and over the solid sidebar (`TALO_THEME=light`);
    - the issue's concrete example on `/tmp/talo-demo`;
    - Cmd+Q with a pending write.
