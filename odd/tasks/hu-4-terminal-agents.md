# HU 4: any CLI agent as a thread

Objective: Claude Code, Codex, Gemini or a command of the user as a thread whose center is a terminal. Branch `feat/hu-4-terminal-agents`, over `feat/hu-46-terminals`, worktree `~/.t3/worktrees/terminal/talo-terminals`. Delivery: `ask-on-risk`.
Runner: `CARGO_INCREMENTAL=0 cargo test -p <crate> --test <file>` with `CARGO_TARGET_DIR` of `talo-side-panel` (little disk); whole suite `cargo test --workspace`. UI copy and docs in English.

## Specs

- **S1 (CA1) – Crear.** Dado un hilo nuevo con una carpeta elegida, cuando selecciono `Codex` en el grupo `Terminal` del control de modelo (#33) y presiono `Start`, entonces se crea el hilo, el comando corre en esa carpeta y el área central muestra su terminal con el foco, sin mensajes ni compositor. Los modelos de chat siguen en los grupos de su agente, como en #10.
- **S2 (CA2) – Misma fila.** El hilo de terminal aparece en la barra lateral con la misma fila que un chat: carpeta, título (inicialmente, el nombre del agente) e icono. Mientras corre muestra `Running` atenuado. Dos hilos pueden tener el mismo título.
- **S3 (CA3) – Comandos configurables.** `Claude Code`, `Codex` y `Gemini` vienen por defecto con los comandos `claude`, `codex` y `gemini`. Una sección `[agents.<id>]` en `~/.config/agent-deck/config.toml` con `command` redefine uno o agrega otro; `name` es opcional y, si falta, se muestra el `<id>`. El comando se ejecuta como lista de argumentos, sin pasar por una shell.
- **S4 (CA4) – Configuración inválida.** Dada una entrada sin `command`, con una lista vacía o que no sea de textos, esa entrada no aparece en el selector, se ve el aviso `Invalid agent "aider" in config.toml: command must be a non-empty list of strings` y los demás agentes funcionan.
- **S5 (CA5) – No se puede iniciar.** Si el programa no existe, se muestra `Could not start Codex: "codex" was not found`; si falta la carpeta, `The folder does not exist: ~/dev/nope`. En ambos casos no se crea el hilo y la selección se conserva.
- **S6 (CA6) – Fin del proceso.** Cuando termina con código 0, la fila muestra `Exited`; con otro código, `Failed`. Sobre la última pantalla se lee `Exited with code 1` y un botón `Restart`, que ejecuta el comando otra vez en el mismo hilo. El hilo nunca desaparece de la lista por sí solo.
- **S7 (CA7) – Detener y cerrar.** `Stop agent`, en el menú del hilo, envía SIGTERM y, si el proceso sigue vivo a los 5 s, SIGKILL. El aviso al cerrar la app cuenta estos agentes junto con los chats en curso. Al reabrir, sus hilos aparecen como `Exited`, con el texto `The agent stopped when agent-deck closed`.
- **S8 (CA8) – Reanudar.** Dado un hilo terminado de Claude Code o Codex con un identificador de sesión guardado, cuando presiono `Resume`, entonces se ejecuta `claude --resume <id>` o `codex resume <id>`, con los argumentos configurados y en la misma carpeta. Sin identificador, o con otro agente, solo aparece `Restart`.

Examples:

```toml
# ~/.config/agent-deck/config.toml
[agents.claude]
command = ["claude", "--model", "opus"]

[agents.aider]
name = "Aider"
command = ["aider", "--no-auto-commits"]
```

```text
# CA3: con esa configuración
Selector, grupo Terminal: Claude Code, Codex, Gemini, Aider
"Claude Code" ejecuta: claude --model opus --session-id <uuid>

# CA4
[agents.aider]
command = "aider"
→ Invalid agent "aider" in config.toml: command must be a non-empty list of strings

# CA6, con command = ["sh", "-c", "exit 1"]
Fila: Failed
Hilo: Exited with code 1   [Restart]

# CA8
claude --model opus --resume 550e8400-e29b-41d4-a716-446655440000
```

Out of scope:

- Saber si el agente trabaja, espera o terminó su turno (#5); aquí solo se sabe si corre y cómo terminó.
- Seguir vivo al cerrar la app (#3).
- Crear, listar y detener desde la línea de comandos (#52).
- Chat estructurado con Codex (#10).
- Convertir un hilo de chat en uno de terminal, o al revés.
- Aplicar el nivel de permisos de #34: el agente usa su propia configuración.
- Editar los comandos desde Settings.

Technical notes of the issue: no terminal adapter in `AgentAdapter`/`AgentService`; signals to the process group; remove `INHERITED_ENV`; no `--session-id` if the command has `--session-id`, `--resume` or `--continue`; the id of Codex only comes with #5.

## Tasks

- [x] T1 (S3, S4, S5, S8) talo-core: `[agents]` of config.toml, what to run, migration 014, state of the row. Inline. Commit 8a06576.
- [x] T2 (S7) talo-terminal: environment of a session, stopping its process group. Inline. Commit a9f3535.
- [x] T3 (S1, S2, S3, S4, S5) talo-app: `Terminal` group, `Start`, the terminal in the center, the row. Inline. Commit 9c0c8d6.
- [x] T4 (S6, S7, S8) talo-app: how it ended, `Restart`, `Resume`, `Stop agent`, the closing. Inline. Commit 9c0c8d6.
- [x] T5 READMEs and whole suite. Commit a9f3535, 8a06576, 9c0c8d6.

## Log

- L1 (2026-12-25, user, verbatim): "me gustaria hacer la #46 y la #4".
- Decisions: the app is called Talo now, so S7 says `The agent stopped when Talo closed`. An agent that the user stopped is `Exited`, with `The agent was stopped`: it did not end by itself with a code. `Restart` of Claude Code is a new session with a new id.
- Evidence: whole suite in batches, every binary passes. `choices_unknown` and `by_project` (`ca6_a_slow_worktree…`) failed once with others at the same time and pass alone. `conversation` and `shell` got the new field; the tests of the schema version say 14.
- The commit of talo-core changes `State` and `Activity`, which talo-app uses: talo-app compiles with the commit after it.
- Not checked: the real window by hand, and the real `claude` and `codex` in it.
- Risk: item 4 (signals to a process group while it ends by itself, or the app closes). The migration only adds columns.
- Independent verifier (item 4): S1-S8 met, no blockers. Four of its notes were fixed test first in e22119e: deleting a thread whose agent is about to run again, an agent that began while the app closed or took the keyboard from its question, and one stopped by the user just before closing.
- Left as they are: a background child that ignores the signals outlives its agent; the branch of a folder can be changed under an agent in a terminal, as the app does not know whether it works (#5); an `agents` that is not a table is ignored without a warning.
- Native review `review-899471661ccdb9c4` (risk, resilience, reliability): approved and acknowledged. Its notes were fixed test first in 001e5e2, except the limit of 2 s after SIGKILL, which has no test: an unreadable `config.toml` is said, the line of invalid TOML, the agent's name in the question to delete. That a failed start is forgotten was not reproduced: it is stored as `Failed`, with a test. The fixes were assessed medium, no review due.
- Whole suite on that commit: the 105 test files and the unit tests pass, none failed.
- Next: the user's OK to install, push and open the pull requests (#46 first, #4 over it).
