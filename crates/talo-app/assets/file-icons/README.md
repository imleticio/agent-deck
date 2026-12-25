# Icons of the files

The icon of each kind of file, for the files of the side panel (`src/file_icons.rs`). Made by
`scripts/file-icons.py` from two npm packages, both MIT:

| Package | Version | Used for |
| --- | --- | --- |
| `@pierre/vscode-icons` | 0.0.14 | the kinds of file it has |
| `material-icon-theme` | 5.41.0 | every other language and tool |

`icons.txt` has an icon per line, as published but for its line breaks and the colour of three that Pierre has only in gray (`TINTS` in the
script); `names.txt` says which names and
which ends of a name have each one, on dark and on light. To update them, extract the packages from
`https://registry.npmjs.org` and run the script with their folders. The logos are trademarks of their
owners, and only say what a file is.
