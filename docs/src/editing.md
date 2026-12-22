title: Editing
order: 4
summary: Keys, cursors, go to definition, formatting on save, and Markdown.

# Editing

## Keys

VS Code's keys: ⌘D adds the next match, ⌥↑ and ⌥↓ move lines, ⌘/ comments in the file's language, ⌘⇧K deletes a line. Readline keys work too (⌃A, ⌃E, ⌃K), and a `:` command line for people who like Vim. ⌘K ⌘S lists every key.

## Cursors and selections

- ⌘D adds the next match, ⌘⇧L selects every match.
- ⌃⇧↑ and ⌃⇧↓ add a cursor above or below; ⌃⇧I puts one at the end of each selected line.
- ⌃⇧→ and ⌃⇧← grow and shrink the selection by syntax.
- Word parts (`camelCase`, `snake_case`) can be moved through and deleted.
- **Text commands** on the selection or the file: sort, unique, reverse, upper, lower and title case, trim, join lines.

## Go to definition

⌘-click or F12 on a name, an import or an import path. ⌃- goes back, ⌃⇧- forward (or the arrows in the split's header). Hold ⌘ to see what's clickable. Works for JavaScript, TypeScript and JSX, Rust, C and C++, and links between Markdown files.

## Web code

- **HTML, JSX, React Native:** `>` closes the tag, `</` finishes it, and renaming a tag renames its closing tag. Suggestions for tags, props, types and import paths, with `tsconfig` path aliases.
- **Abbreviations:** type `View.card>Text*2` and press Tab. In React Native files `.card` becomes `style={styles.card}`; elsewhere `className` or `class`.
- **Colour swatches** before `#hex`, `rgb()` and `hsl()` values.
- **TypeScript errors** shorten long types at the end of the line; hover (or ⌘K ⌘I) for the whole explanation, step by step.

## Formatting and saving

Auto save writes a file one second after you stop typing (`:autosave off` turns it off). With **Format** on in the status bar (`:formatonsave on|off`), both auto save and ⌘S format the file first. The space or empty line you were typing stays, and ⌘Z undoes the formatting.

<video src="img/format-on-save.mp4" autoplay loop muted playsinline controls aria-label="A one-line SQL query is laid out by auto save"></video>

| Files | Formatted with |
|---|---|
| JavaScript, TypeScript, CSS, HTML, Markdown, YAML | Prettier or Biome, from the project |
| JSON | the project's Prettier or Biome, else the app |
| SQL | the app |
| Rust | rustfmt |
| Go | gofmt |
| Python | ruff, black, autopep8 or yapf, the project's own first |
| Java | google-java-format |
| C, C++, Objective-C | clang-format (Xcode's works) |
| Swift | swift-format (Xcode's works) |
| Shell, TOML, Lua, Terraform | shfmt, taplo, stylua, terraform |

When a formatter is missing, ⌘S saves anyway and says what to install. Saving never writes over a file another program changed since it was read: it asks which version to keep.

## Sticky scroll and folding

The function, class or heading you're in stays at the top (up to three levels; a click goes there). `:sticky on|off`.

## Markdown

A Markdown file opens as text, as its page, or both side by side: Settings › Markdown, or the Code, Preview and Beside switch in its bar. The page draws tables, task lists, Mermaid diagrams and code, follows links between files, and exports to HTML or PDF.

## New files

⌘N opens a new untitled file; `:type` sets its language, ⌘S asks where to save it. Untitled files are kept with the project until you save or close them.
