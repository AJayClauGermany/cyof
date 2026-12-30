# Existing tools, and where cyof fits

Researched December 2026, from the pages linked below. Claims are those pages' own; the tools were not run.

## The tools

| Tool | What you get | What decides the content |
|---|---|---|
| [Archify](https://tt-a1i.github.io/archify/) | Interactive architecture diagrams as one HTML file | An agent writes typed JSON; a local renderer validates and draws it. A separate code analysis view is static |
| [Floorplan](https://www.everydev.ai/tools/floorplan/llms.txt) | A zoomable map: app, part, file | Scripts scan and lay out; an agent names the parts and describes them |
| [Understand Anything](https://betterstack.com/community/guides/ai/understand-anything.md) | A knowledge graph with a dashboard and tours | Tree-sitter finds the structure; LLM agents add summaries, layers and domains |
| [Anatomy](https://www.everydev.ai/tools/anatomy/llms.txt) | An illustrated machine that stands for a concept | An agent, entirely. It explains ideas, not code |
| [archmap](https://pkg.go.dev/github.com/aidarbn/archmap) | One offline HTML map with a call graph and entry points | Static only: tree-sitter and hand-written parsers |
| [repoarch](https://pypi.org/project/repoarch/) | Module diagrams from imports | Static only: Python's `ast`, and regular expressions |
| [Sourcetrail](https://en.wikipedia.org/wiki/Sourcetrail) | A desktop source explorer with a dependency graph | Static only, from an index. Discontinued in 2021 |
| [rustdoc](https://doc.rust-lang.org/rustdoc/how-to-read-rustdoc.html) | Linked reference pages per item | The compiler. Rust only |

"Anatomy" could mean several skills. This is the best-known one, and it does not map code.

## What that leaves open

- The first three depend on an agent for the words a person reads. They need tokens, and the result can be wrong or change between runs.
- The static tools mostly draw maps. A map shows everything at once, which suits "how big is this?" better than "what happens next?". archmap is the closest relative; its page says it has no search.
- rustdoc has the right form, a page of linked signatures, but for one language. It lists what an item *is*, not what it *uses*, and sorts by kind, which hides how a file is laid out.

cyof takes rustdoc's form, adds "uses, in order" and entry points, keeps source order, and covers several languages. It can sit beside the agent tools: `--json` gives them a graph to start from.

## Choices

**Tree-sitter, not compilers or language servers.** It parses every target language with no build, no installed dependencies, and tolerance for broken code. The cost is that types are not known. cyof makes up part of that by following stated types, and marks what it guesses.

**Own name resolution, not stack graphs.** [tree-sitter-stack-graphs](https://docs.rs/tree-sitter-stack-graphs/latest/tree_sitter_stack_graphs/) is a general framework that needs a rule set per language. Scope walking plus an import resolver per language was smaller, and also gives the order of uses and the receiver types.

**Certain or possible, nothing in between.** A scale of confidence would ask the reader to weigh numbers. One label says "check this one".

**Entry points from manifests.** [Knip](https://knip.dev/explanations/entry-files) solves this for JavaScript by reading `package.json` and tool configuration, with conventional names as a fallback. cyof does the same for each language.

**One page.** Anchors make every item linkable and the browser's back button work, with nothing to serve. Off-screen sections are not laid out, so large projects stay usable.

**CSS counts.** Class names, custom properties and keyframes are names defined in one place and used in another, so they fit the same model. Matches in stylesheets that a file does not itself load are marked possible.

## Measured

Release build on a 4-core machine; page load in headless Chromium.

| Project | Files | Items | Time | Page | Load |
|---|---|---|---|---|---|
| Django 5.1, without tests and locales | 1,161 | 13,413 | 0.6 s | 19 MB | 1.2 s |
| Django 5.1 | 3,299 | 38,826 | 1.7 s | 72 MB | 4.5 s |

As a check on accuracy, every certain link in Django, Flask, just, preact and TanStack Query was compared with the source line it came from: does that line mention the target's name, or the name it was imported under? All did in Django and Flask. The exceptions sampled elsewhere were enum variants, which link to their enum, and renamed exports. This shows links start in the right place. It does not prove each one ends in the right place.

## Next

- Vue, Svelte and Astro components
- Splitting very large projects into several pages
- A diagram view built on the JSON
