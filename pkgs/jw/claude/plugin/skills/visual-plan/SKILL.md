---
name: visual-plan
description: Render a plan or decision as one self-contained HTML page the user reviews in the browser (diagrams, option cards, annotations, form answers) and publish it with `dashboard`. Use at a plan gate (high-stakes plan awaiting approval) or when the user asks to see a plan visually.
---

# Visual plan

The page is a view of the plan for the user to annotate and answer. The Markdown plan (the plan text, later the MR description) stays the source of truth: never put anything only on the page, and never replace the Markdown with it.

## Write the page

One `.html` file, at most 2 MiB:

- Inline CSS and SVG only. No external requests: no CDN, web fonts, remote images or scripts from the net. Plain inline `<script>` is fine but rarely needed.
- Light and dark: `color-scheme: light dark`, a `prefers-color-scheme` media query, colors as CSS variables. Set both `background` and `color` on `body`: the panel's iframe background is white. Readable at narrow width (fluid layout, no fixed widths over ~40rem, `<meta name="viewport" content="width=device-width, initial-scale=1">`).
- SVG diagrams: every node has an `id` and a `<title>` with its plain-text name as a direct child of the element carrying that `id`: the user's notes on a node arrive as that id and title.
- Tables get a `<caption>`, the header row first and the first column naming the row; no `colspan` or `rowspan`. Notes on a cell arrive with its table, row (first cell) and column (header cell at the same index).
- Give every section and card an `id`, so notes point at something stable.

### Shape: short, diagrams first

The user reads the page in about three minutes; long prose pages are hard to digest. `template.html` next to this file is the page: its `<style>` styles every component, and only its headline (top) and questions (bottom) are fixed. `components.html` is the library: one snippet per component. Between headline and questions, compose the plan from those snippets: pick what shows this plan best, repeat a component as often as it helps (three diagrams are fine), omit the rest, and order by what the user needs to see first. Don't write your own CSS beyond a one-off tweak.

Recipes, as starting points rather than layouts:

- Architecture brief: target layout graph per host or cluster, a layered stack for what runs on what, a sequence diagram per important interaction, before → after, risks.
- Decision: callout with the question, option cards for each direction, one comparison table per concern, a bar chart when a number decides, risk matrix, details with the assumptions.
- Rollout or status: phases (one per slice or MR), status table with blockers, flow row or sequence for the cut-over, risk list, fact tiles in the headline for what's done and what's blocked.

On revisions, put the notes table ("Your notes → what changed", one short phrase per cell) right after the headline. It replaces the previous one; no history of earlier revisions.

Prose is a sentence here and there, never paragraphs. Leave out rejected-option essays, full critic reports and assumption lists: they stay in the Markdown plan. Show at most five risks, one line each, and fold the critics' concerns that still matter into the risks or questions.

### Components

Snippets in `components.html`; colour variants are classes, never inline colours.

| Component | Use for | Markup |
|---|---|---|
| Headline | title, stakes, summary (fixed, in the template) | `section.hero` with `.eyebrow`, `h1` + `.pill.bad` "Stakes: high" (`.warn` medium, `.ok` low), `p.lead`, optional fact tiles |
| Fact tiles | 2-4 key numbers | `.facts > .fact[.ok/.warn/.bad]#id > b + span` |
| Callout | the one thing to notice | `.callout.info/.warn/.danger/.ok#id > p` |
| Pill | status, severity, chosen | `span.pill.ok/.warn/.bad/.info` (none = neutral); always with a word, colour is never the only signal |
| Notes table | revisions only | plain `table` "Your note / What changed" |
| Graph diagram | topology, data flow | `figure.diagram#id > svg` + `figcaption`; nodes `g.node[.new/.chg/.ext/.gone]#id > title + rect + text.t + text.s`, hosts `g.group#id`, edges `path.edge[.warn]` + `text.elabel`. viewBox about 760-800 wide; narrow screens scroll it |
| Sequence diagram | order of calls between parts | same SVG classes: participants as nodes, `path.life` lifelines, `path.edge` calls, `path.edge.ret` replies, `rect.act` active spans; number the labels |
| Flow row | a linear chain of 3-6 steps | `ol.flow > li.node[...]#id > b + span`, between them `li.edge[.warn]` with the edge label; stacks vertically on narrow screens |
| Layered stack | layers of a system, image or MR stack | `.stack > .layer[.new/.chg/.ext/.gone]#id > b + span [+ .pill]`, top layer first |
| Before / after | what goes, stays, is new | `.ba > .before#id, .after#id > h3 + ul`; `li` kept, `li.new`, `li.gone > b + span.to` (struck through, "→ replacement") |
| Phases | timeline, slices, MR stack | `ol.phases > li.phase[.done/.now/.wait/.blocked]#id > b + span`; numbered automatically |
| Status table | blockers per item | plain `table` with a `.pill` in the status column |
| Bar chart | a few numbers to compare | `.bars > .bar[.ok/.warn/.bad]#id > b + span[style="--v:PCT"] > i` (value text) |
| Option cards | directions with trade-offs | `.options > article.option[.chosen/.rejected]#id > header(h3 + .pill) + p + ul.pros + ul.cons` |
| Comparison table | options against criteria | `table.compare.pick-N` highlights column N (2-5); marks `span.yes` ✓, `span.no` ✕, `span.meh` ~ |
| Risk matrix, risk list | top risks | `.matrix`: keep the 3×3 skeleton, put `span.chip#id` codes into cells; `ul.risks > li#id > .pill + span` |
| Details | contract, assumptions (`path:line`), sources | `details.more#id > summary` |
| Questions | answers back to the session (fixed, last) | `.card#id > b + .q > label > input[data-question] + span`; `em.rec` marks the recommended choice |

The graph and sequence edges take their arrowheads from the hidden `svg.defs` at the top of the template's body: keep it.

### Questions

Answers are collected from form controls marked `data-question="<key>"` (key: 1-100 characters of `[A-Za-z0-9_.-]`).

- Always one radio group `data-question="decision"`: `approve`, one value per option, `revise`. Mark the recommended one in its label, but never preselect.
- Other open points: radio, checkbox, select, text input or textarea with their own `data-question="<key>"`, each with a visible label. Several checkboxes of one key are sent comma-joined.
- Only controls the user changed are reported, from real user input (trusted events); untouched controls, preselected values and changes made by a page script are not sent. So never preselect a value you want back: a default the user leaves alone is not an answer.
- `data-label="<text>"` on a question's control or on a container around it sends that text with the answer, so the answer is readable without the page.
- No `<form>` element, no submit button, no links to external pages: the review panel sends the answers.

## Publish

1. Write the file to the session scratchpad directory (the one the system prompt names) or, without one, `$XDG_RUNTIME_DIR`. Never commit it, attach it to an MR/PR, use the Artifact tool or upload it anywhere.
2. `dashboard publish <file> "<title>"`. It needs `$AGENT_SESSION`, which subagents inherit, so the feedback reaches the session that spawned you; without it, return the file path instead of publishing. It prints the review URL. The user gets a desktop notification and opens the page.
3. Return the review title as your result. The caller ends its turn: it does not wait, poll, or ask the same question in chat; the feedback arrives later as a message.

## Feedback

A message starting "Feedback from the user on plan review" carries the user's notes (target and text), the Page answers and the message they typed. Page answers hold only the controls the user changed themselves, so they are the user's decisions; a question missing from them was left unanswered.

- Apply the notes to the Markdown plan first (the architect only returns plan text: re-brief it for a redesign), then edit the existing HTML to match: change what the notes touch and keep the ids stable. The page shows the current plan only; replace the notes table instead of adding "what changed since rN" sections. Rewrite it from the template when it has grown long.
- The message always says "Revise ... publish again". Publish the same file again only when a revision is needed: `dashboard publish <file> "<title>"` makes the next revision of the same review.
- A gate is approved by `decision=approve` in the Page answers, by text the user typed in the review (the message or a note) approving it, or by a message from the session you report to. Typed text wins over a conflicting page answer.
- After an approval, continue the work and do not publish again. If it approves with conditions, apply them and say so.
