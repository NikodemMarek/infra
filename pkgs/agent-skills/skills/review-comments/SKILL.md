---
name: review-comments
description: How to word code review comments and thread replies on merge/pull requests — drafts the user reads and rewords first, one idea per comment showing the current and the proposed code, no labels except `nit:`, internal abbreviations expanded, one overall comment for the user on the patterns the touched code uses, in Polish unless the author writes in English, with suggestion blocks where they fit. Use whenever you write review feedback meant for a merge/pull request author or reviewer, e.g. before `forge pr review` or when drafting replies to review threads.
---

# Review comments and replies

Drafts are read by the user first, who rewords them for the author. Each comment must be understandable without opening the file and worth the author's time: one point, said once, with what to do about it.

## Language
- Write in **Polish** by default.
- Write in **English** if the person you address communicates in English:
  - a new comment or the overall comment: the author, judged by the title, description and their own comments;
  - a reply in a thread: the person you are replying to, i.e. the language of that thread.
- If unsure, use Polish. Never mix languages within one comment.
- Keep code identifiers, error messages and established technical terms as they are (`race condition`, `deadlock`, `null`); do not translate them.
- Polish style: plain, direct and polite. Prefer impersonal forms ("Tu brakuje…", "Proponuję…", "Warto…") over addressing someone with "Pan/Pani"; correct diacritics always (ą, ć, ę, ł, ń, ó, ś, ź, ż).

## A comment
- **One finding per comment**, placed on the line it is about.
- No label or prefix (no `[bug]`, `**[błąd]**`, `Issue:` …). The only prefix is `nit:` for a nitpick, e.g. `nit: literówka w nazwie`.
- Minimal markdown: only `` `code` `` and ``` fenced blocks. No bold, headings, lists or links unless a list is truly needed.
- Very concise text: usually one sentence, at most two. Say what is wrong and what to do; add why only if it is not obvious.
- Show the code: the current snippet (the few lines the comment is about, in a ` ```lang ` block) and the proposed code (a suggestion block when it fits, else a ` ```lang ` sketch). Skip the proposed code only for a question.
- No unexplained project- or organization-internal abbreviations and codes (names of internal systems, modules, tickets): write each out the first time it appears in a comment. Common technical abbreviations like `TTL`, `DTO`, `SQL`, `HTTP` stay as they are.
- Be specific: name the variable, the input, the case. "Może być problem z wydajnością" is useless; "`findAll()` w pętli robi N zapytań" is useful.
- No filler: no greetings, praise, apologies, restating what the code does, or "być może warto by było rozważyć".
- Uncertain? Ask a short, concrete question ("Czy `id` może tu być `null`?").
- Don't repeat points already raised in existing threads; reply in that thread instead.

## Suggestions
Add a suggestion block when the fix is **local, small and certain**: a few lines at the commented line, that you can write exactly.
- Only on inline comments on the new side of the diff.
- The block replaces the commented line: ` ```suggestion ` … ` ``` `. On GitLab, replace a range with ` ```suggestion:-N+M ` (N lines above, M below the commented line).
- Reproduce the indentation and surrounding code exactly; the author applies it with one click, so it must compile.
- The fence must start at column 0 with exactly three backticks.
- One suggestion per comment. Put the explanation sentence and the current snippet above it.
- No suggestion when the fix spans several places or files, needs a design decision, or you are not sure of the exact code; describe it, or show a short sketch in a normal ` ```lang ` block.

## Replies in a thread
- Post them as drafts (see Submitting), never directly.
- Answer the point directly in 1–2 sentences.
- If the author is right, say so plainly and drop the point; don't restate their explanation ("Racja, dzięki.").
- If you still disagree, give the reason or the failing case once, without repeating the original comment.
- If the change fixed it, a short confirmation is enough ("Poprawione, dzięki.").

## Overall comment
Every review has exactly one, the `summary` field of `forge pr review` (a general, non-inline draft note on GitLab, the review body on GitHub). It is written for the user, not the author: the user reads it to understand the change and picks what to forward. Same language rule as the comments. Never a summary or verdict of the inline comments. Short lists are fine here; keep each item to one or two sentences. Three parts, headed in the comment's language:
- Wzorce: the programming patterns, archetypes and design choices the touched code uses (e.g. strategy per type, static utility class, builder, exceptions for control flow), each judged on readability, extendability and how future-proof it is.
- Propozycje dla autora: concrete changes, each naming the class or method.
- Zmiany przygotowawcze: cheap preparatory refactors in the touched code (extract a method, introduce a type, move a responsibility) that would have let this change be written more cleanly, with what they would simplify. Write "brak" when there are none.

## Submitting
- Comments, replies and resolves go to the merge/pull request only as drafts with `forge pr review <url>`, the review JSON on stdin in a quoted heredoc (format: `forge pr review --help`). The user publishes them; never publish or approve.
- Thread ids for `replies` come from `forge pr comments <url>`. `resolve` (GitLab only) only when the thread is settled.
- With drafts already there, `forge pr review` adds to them once you have read them: `forge pr drafts <url>`, then pass its `digest` as `--drafts`.
- Fix or drop a draft you wrote with `forge pr draft edit <url> <id>` (new body on stdin) or `forge pr draft delete <url> <id>`. Only drafts with `"own": true` in `forge pr drafts` (created by forge, unchanged since): the rest are the user's or the user already reworded them, and forge refuses. Report a change you would make to those as text instead.

## Examples
Indented here only for display; in the real comment every line, the fences included, starts at column 0.

With a suggestion:

    `timeout_ms` jest w milisekundach, a `time.sleep()` bierze sekundy.
    ```python
        time.sleep(timeout_ms)
    ```
    ```suggestion
        time.sleep(timeout_ms / 1000)
    ```

Without one (fix in more than one place):

    `HashMap` współdzielony między wątkami, równoległe `put` gubią wpisy. `ConcurrentHashMap`?
    ```java
    private final Map<String, Session> sessions = new HashMap<>();
    ```
    ```java
    private final Map<String, Session> sessions = new ConcurrentHashMap<>();
    ```

With an internal abbreviation written out:

    limit dla PRV (podgląd raportów) to magic number, przenieść do konfiguracji?
    ```ts
    if (rows.length > 500) {
    ```
    ```ts
    if (rows.length > config.reportPreviewMaxRows) {
    ```

Nitpick:

    nit: `fn get_usr` → `fn get_user`

Overall comment:

    Wzorce:
    - osobna funkcja `export_*` na każdy format (CSV, JSON), wybierana w `match` w `export()`: czytelne, ale nowy format to zmiana w `match`; słownik format → funkcja byłby otwarty na rozszerzenie.
    - moduł `utils.py` z parsowaniem dat: czytelny, trudny do testowania (strefa czasowa na sztywno), z czasem rozrośnie się w worek na wszystko.
    Propozycje dla autora:
    - `export()` zwraca `str | None` z błędem; lepszy byłby wyjątek `ExportError` albo wynik z listą błędów.
    Zmiany przygotowawcze:
    - wyciągnięcie wspólnego nagłówka z `export_csv` i `export_json` przed zmianą: nowe pole trafiłoby w jedno miejsce zamiast dwóch.

English reply in an English thread:

    Fair point, dropping this.
