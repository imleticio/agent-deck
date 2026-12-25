# Side panel and details card

Objective: bring T3 Code's right panel (views in tabs) and its details card to Talo. Branch `feat/side-panel`, in the worktree `~/.t3/worktrees/terminal/talo-side-panel`, over `db3370a` plus the motion work that was not committed on `main`. Delivery: `ask-on-risk`.
Runner: `CARGO_INCREMENTAL=0 cargo test -p <crate> --test <file>`; whole suite `cargo test --workspace`. UI copy and docs in English.

## Specs

- **S1 Top bar buttons.** Three buttons at the end of the thread's bar, as in the first image: details card, bottom panel (the terminal, Cmd+J), right panel. With the right panel open, the last two and a `Maximize` one are on the panel's own bar, as in the second image, and the details one stays on the thread's.
- **S2 Right panel.** Opens at the right of the chat. Its bar has a tab per open view and a `+`. 540 px at first, from 360 px to 70 % of the window, dragged by its edge; the width survives a restart. In a window under 980 px it covers the chat. Maximized, it covers it too. The tabs are per thread and stay while the app runs; those of a new thread go with it when its first message is sent.
- **S3 Launcher.** Without a tab chosen it shows `Open a view` and the list of the second image, each with its icon and its key: Browser `B`, Terminal `T`, Files `F`, Diff `D`, Pull request `P`, Linked items `L`, Side chat `S`. The key opens it while the launcher has the keyboard. Those that cannot open now are dimmed and do nothing. "Dispositivo" (device) is not there: "obviametne lo del dispsotiviso todavia no por que no esta escalabale par esto peor despues".
- **S4 Diff** (issue #40 CA2 to CA8). Uncommitted, Branch and all the changes against the base.
- **S5 Files.** The files of the thread's folder as a tree, with search, and the chosen one as highlighted text.
- **S6 Terminal.** A shell in the thread's folder per tab, independent of the bottom one.
- **S7 Browser.** A real web view inside the panel, with address bar, back, forward and reload; its chevron lists the local servers that are listening.
- **S8 Pull request.** The one of the thread's branch: state, checks, reviews, description and comments; without one, a form to create it, that asks before publishing.
- **S9 Linked items.** GitHub issues and pull requests linked to the thread by their link, with their state; kept in the database.
- **S10 Side chat.** A second chat beside the thread, that knows what was said in it and changes nothing in it.
- **S11 Details card.** Over the chat, as in the first image: the computer's name; `Current checkout` with its menu; `Open in VS Code` with the other editors found; `Add project script` and the scripts; a line; the branch with its menu; `Changes vs. origin/main` with `+2072 −132`, which opens the diff. The chat goes aside for it (L12: "cuando esta abierto el sidebar el coso de la derecha tapa el caht").
- **S12 Motion.** Everything opens, closes and changes with motion, stops with Reduce Motion or when the window cannot be seen, and nothing jumps.
- **S13 Subagents** (issue #76, CA1 to CA10). As in the user's third image: a tab of the panel for a subagent or a workflow of the thread, with its state, how long it has worked and a stop button; for a workflow, its phases and its agents, each with its state and time; and inside one of them, what it says and does, live. Opened from its row in the thread.
- **S14 Branch and repository over the message field.** As in the user's fourth image, a row right over the message field, as wide as it: at the left the branch icon, the branch and a chevron, which opens the branch menu of S11; at the right GitHub's mark and the name of the repository. "que la rama este del leado izquierdo y no en el medio y en lado derecho este el logo de github con el nombre del repo". It takes the place of the block in the middle of the new thread, and of the path and branch by the title of a thread. Only in a new thread since L12: as its first message is sent, the row goes away with motion ("solo lo dejaria cuanod es nuevo chat").
- **S15 Accent without violet** (L9). "no me gusta eso que está violeta, por que cuando pongo un fondo con una imagen, no se ve buen el color violeta es raro". The accent has no hue in either palette; links in replies are blue; the name of the project in a new thread is underlined.
- **S16 Icons of the files** (L14). "me gustaria que tuviese iconos", as in the image of T3 Code: in the tree and in the tab, by the kind of file. From published sets, not drawn here: "no puedes sacar de algun lados los iconos? por que puede hsaber gente ue usen otros lenguajes".
- **S17 A file is read whole** (L14). "cundo elija un archuvo lo pueda leer completo sin necesidad de agrandar la pantalla o de tener que crrer": its lines wrap at the width of the panel.
- **S18 Editing** (L14). "tambien que permital a edicion de los archivos": in the panel, saved with Cmd+S or `Save`. Nothing is lost: not what was typed, nor what somebody else wrote in the file meanwhile.
- **S19 The background darkens at once** (L14). "hay un bug que a veces que cuando mando e l msj tarda en oscureserese el chat".

Assumptions (not said by the user): the keys above are the image's; the chevron of Browser lists local servers; the side chat forks the agent's session; a new worktree from the card is issue #8, and several terminals at the bottom issue #46.

## Tasks

- T1 (S1, S2, S3, S6, S12) shell of the panel, launcher, terminal tabs, motion, preferences. Inline. Done: see the commit of the panel's shell.
- T2 (S4) diff. Delegated: parallel units with their own files. Done, merged in d5e225b.
- T3 (S5) files. Delegated, idem. Done, merged in 5262010.
- T4 (S7) browser. Delegated, idem. Done, merged in 48861e7.
- T5 (S8, S9) pull request and linked items. Delegated, idem. Done, merged in 9d7a8ca.
- T6 (S10) side chat. Delegated, idem. Done, merged in a1a0433.
- T7 (S11) details card. Delegated, idem. Done, merged in 472a034.
- T9 (S13) subagents. After T6 is merged: both change the Claude adapter.
- T10 (S14) row over the message field. Inline, after T7 is merged: it uses its branch menu. Done, 5852019.
- T11 (S15) accent. Inline. Done, c965572.
- T12 (S19) haze of a thread rendered before its first message. Inline. Done, 3c8aabc.
- T13 (S17, S18) wrapped text, editor, safe write. Inline. Done: see its commit.
- T14 (S16) icons. Inline. Done: see its commit.
- T8 (all) integration, whole suite, review, README.

## Log

- **L1** (2026-12-25, the user, verbatim): "me gustaria agregar esto a talo, [Image: image.png], obviametne lo del dispsotiviso todavia no por que no esta escalabale par esto peor despues todo lo otro me gustaria". Two images of T3 Code: its details card and its right panel with `Abrir una vista`.
- **L2**: the working tree of `main` had the motion work, installed and not committed, waiting for the user's OK. It is copied here as the first commit, local only; `main` was not touched.
- L3 (2026-12-25) T1 done. Migration 013 (scripts, links, `side_of`) goes with it, so that the parallel units share it: an app from before does not open the database after it. Checks: `cargo test --workspace`, all pass; clippy only says that the stubs of T2 to T7 are not used yet.
- L4 (2026-12-25) T2 to T7 started: a writer each, in worktrees `talo-sp-{diff,files,browser,github,side-chat,details}` with branches `feat/side-panel-*` from fbed41a, merged here at the end.
- **L5** (2026-12-25, the user, verbatim, with an image of T3 Code's panel showing a workflow and its six agents): "tengo una duda en que hu tnemos esto de la derecha de los sub agentes ? por que me gustaria implemetnarlo". No issue has it: #30 CA8 (closed) is only a row per subagent with its state. Claude Code 2.1.358 offers `--forward-subagent-text` and sends `parent_tool_use_id`; to prove with recorded traffic: what it tells of a workflow's agents, and whether work in the background goes on after the turn's result in `--print`.
- **L6** (2026-12-25, the user, verbatim): "crea la hu". Issue #76 created; its three open questions are answered with recorded traffic before T9 starts.
- **L7** (2026-12-25, the user, verbatim, with an image of that row: `feat/github` with a chevron at the left, GitHub's mark and `Talo` at the right): "por que en estos cambios quiero que vayan tambien esto [image] que la rama este del leado izquierdo y no en el medio y en lado derecho este el logo de github con el nombre del repo". Assumptions: the name is that of the `origin` remote on GitHub, and that of the folder, with its icon, when there is none; in the new thread the repository can still be chosen and removed; the folder's path is seen by resting the pointer on the name.
- L8 (2026-12-25) T2 and T5 merged: their tests pass together (talo-core 49, talo-app 60). The whole suite and the review wait for the rest.
- **L9** (2026-12-25, the user, verbatim): "Sabes que no me gusta eso que está violeta, por que cuando pongo un fondo con una imagen, no se ve buen el color violeta es raro". Assumption: it is the accent, not the state color of a question nor of a merged pull request, which stay.
- L10 (2026-12-25) T3, T4, T6, T7, T10 and T11 done. Also: the bottom terminal opens and closes with motion (f8ebe40), `lsof` and `scutil` are found without `/usr/sbin` in the search path (ba9267f), READMEs.
- **L11** (2026-12-25, the user, verbatim): "puedes volver a hacer lo fix? lo baje opus mid sin el ultracode". The confirmed findings of the own review (git and GitHub, browser, views, shell and data) are fixed inline, each with a test where one can run: the browser's, in `examples/web_view.rs`.
- **L12** (2026-12-25, the user, verbatim, with images of the row and of the card over the messages): "eso lo de la rama y el coso del repo cuando ya se este dentro del chat no lo pondria, solo lo dejaria cuanod es nuevo chat, asi que vas a necestiar encontrar una forma de implmentar ese cambio edianate una animacion, a mi me gusta mucho las aniamciones de apple asi quejuega con eso, lo mismo que tenemos un bug cuando esta abierto el sidebar el coso de la derecha tapa el caht". Done: `motion::tuck` and `split::aside`.
- **L13** (2026-12-25, the user, verbatim, with an image): "creo que rompi el sidebar, por que no me aparece como teniamos antes". `By project` was off, and the filter on. The image also has the window's buttons where macOS puts them: they are centered again also when the window gets or loses the focus and in another screen. Not reproduced.
- **L14** (2026-12-25, the user, verbatim, with two images of T3 Code: the tree with icons and an open file): "hay un bug que a veces que cuando mando e l msj tarda en oscureserese el chat, lo mismo que me gustaria que tuviese iconos y cundo elija un archuvo lo pueda leer completo sin necesidad de agrandar la pantalla o de tener que crrer como ahcemo  ahora y tambien que permital a edicion de los archivos". Then, about icons drawn by hand: "no puedes sacar de algun lados los iconos? por que puede hsaber gente ue usen otros lenguajes". Risk of T13: item 1, it overwrites files of the user.
- L15 (2026-12-25) T12, T13 and T14 done. `cargo test --workspace`: 1008 pass, 7 ignored; five binaries failed with others running and passed alone (`choices`, `choices_unknown`, `by_project`, `requests`, `opencode_2`). Clippy is clean. Merged as the user asked: "eso si comitea y mergealo al repo". Pending: an independent check of T13, that was cut without a result; the install, with the user's OK; T9.
- L16 (2026-12-25) Installed. The independent check of T13 found four ways to lose what was typed, and none to lose a file: `Close Without Saving` stayed in force after the app stayed open; undoing around a `\r` alone panicked; the changes of a file that was gone could not be opened; `Reload` kept the old mark at the start. Each fixed after a test that failed. Known limit: with the folder gone and its thread deleted, those changes cannot be reached.
