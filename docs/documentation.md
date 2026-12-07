# Documentation

This book lives in `docs/` and is built with
[mdBook](https://rust-lang.github.io/mdBook/), from the repository root:

```sh
mdbook serve --open   # rebuilds on every save
mdbook build          # into target/book
```

A new chapter is a Markdown file in `docs/` listed in `docs/SUMMARY.md`.
Diagrams are ` ```mermaid ` blocks, drawn on GitHub and in the built book
alike.

## What goes where

| Where | What |
|---|---|
| This book | How Airi behaves and how to run it, build on it and develop it: endpoints, settings, commands, workflows, and the contracts a module of your own relies on. |
| A crate's README | That crate's reference and design: its services, events, permissions, configuration keys, and why it is built the way it is. |
| Doc comments | How the code works, beside the code. |
| `AGENTS.md` and the skills under `.agents/skills/` | The rules for writing code in this repository. |

The book describes behaviour, not implementation, so changing the code
leaves it as it is. It names what a reader runs or edits (commands, compose
files, scripts, directories), never the code behind them: no source files,
types, functions or registration code. Where a reader needs those, it
points to what holds them: a crate's README, the example module, or a
command that finds them (such as the search for the example's
[registrations](add-a-module.md#finding-the-registrations)). Text the book
shares with the repository's README is marked with an anchor there and
included with mdBook's `include` directive, never copied.
