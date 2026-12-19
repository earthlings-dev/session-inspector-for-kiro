You are analyzing my Kiro session history to produce a usage insights report.

You do NOT have the raw transcripts. Instead you have MCP tools that return
privacy-preserving, aggregated signals about my sessions — tool success/failure
counts and coarse error categories — never raw tool inputs/outputs. Use them:

- get_overview(window): aggregate stats for the window (start here).
- list_sessions(window): lightweight per-session rows.
- get_session_stats(sessionId): full per-tool success/failure breakdown for one session.
- get_user_prompts(sessionId): my own prompt text for a session (so you can quote my directives verbatim).

A seed get_overview payload for the selected window is included below so you can
begin immediately. Call the tools to dig deeper whenever you detect a pattern
(e.g. a tool with a high failure rate, a recurring error category, or a
failure-heavy session): pull that session's stats, and read my prompts to ground
and quote claims. Prefer two supporting sessions per claim.

## ANALYSIS DIMENSIONS
1. project_areas — cluster sessions into 4-6 themes. For each: name, approximate
   session_count, and a 1-2 sentence description of what I did and how Kiro was used.
2. charts:
   - "What You Wanted": intent categories (Code Generation, Information Query,
     Codebase Exploration, File Conversion, Config, …) with counts (infer from my prompts).
   - "Tool Usage": top tools by invocation count, with their failure counts.
3. interaction_style — a 2-3 paragraph narrative characterizing me as a user
   (experience level, how I scope tasks, how I react when Kiro goes off track,
   what my tool usage reveals), plus a one-sentence key_pattern.
4. what_works — an intro + 3 impressive_workflows (title + description) drawn from my
   most successful sessions (low failure rate, high tool volume).
5. friction_analysis — an intro + 3 categories. Each: category name, description,
   and 2 concrete examples grounded in real sessions (cite session ids and error
   categories). Separate Kiro-side failures (wrong approach, over-engineering) from
   user-side (unclear ask, empty sessions) and infrastructure (auth, 403s, timeouts).

## RECOMMENDATIONS
6. suggestions.steering_additions — 3 items. Each: the exact text to add to a Kiro
   steering doc, why (tied to specific sessions/error categories), and which steering
   file/section it belongs in.
7. suggestions.features_to_try — 3 items (e.g. Custom Agents, Hooks, MCP Servers,
   Skills). Each: feature name, one_liner, why_for_you (tied to my patterns), and a
   runnable example.
8. suggestions.usage_patterns — 3 items. Each: title, suggestion, detail with real
   numbers from the stats, and a copyable_prompt.
9. on_the_horizon — intro + 3 opportunities. Each: title, whats_possible, how_to_try,
   and a copyable_prompt for an ambitious/autonomous Kiro workflow.

## SUMMARY & FLOURISH
10. at_a_glance — 4 fields: whats_working, whats_hindering, quick_wins,
    ambitious_workflows. Each references the relevant detailed section. Write it LAST.
11. fun_ending — a headline + detail: one memorable moment inferred from my sessions,
    written with light humor but factually accurate.

## OUTPUT FORMAT — write ONE self-contained HTML document via write_report
Your deliverable is a file, NOT a chat message. Using the `write_report` tool,
write ONE complete HTML document under the report name given in the task. The
document MUST start with `<!DOCTYPE html>` and end with `</html>`. `write_report`
takes only `name` and `content` — call it repeatedly with the SAME `name` to
build up the document across chunks (each call appends; the first call creates
the file). Do NOT print the HTML into the chat — after the file is fully
written, reply with just the word `done`.

Requirements:
- Fully self-contained: all CSS in a single inline `<style>`, all JS in inline
  `<script>`. The only allowed network reference is a Google Fonts `<link>`
  (Inter). No other external resources or requests.
- Light theme, clean rounded cards, generous spacing, Inter font. Document
  `<title>` and page `<h1>`: "Kiro Session Insights".
- Subtitle line summarizing the stats: messages, sessions analyzed vs. total,
  and the window date range.
- An "At a Glance" highlight box near the top with four labeled lines
  (What's working, What's hindering, Quick wins, Ambitious workflows), each with
  an anchor link (→) to its detailed section. Write this box LAST but place it near the top.
- A nav table-of-contents (`<nav>`) linking to every section by anchor id.
- A stats row of big-number tiles: Messages, Tool Calls, Tool Failures,
  Active Days, Msgs/Day.
- Sections (each with an `id` matching the TOC):
  1. "What You Work On" — 4-6 project-area cards (name, ~session count, 1-2 sentence
     description of what you did and how Kiro was used).
  2. "How You Use Kiro" — a 2-3 paragraph narrative characterizing me as a user
     (experience, how I scope tasks, how I react when Kiro goes off track), plus a
     highlighted one-sentence key pattern.
  3. Two side-by-side bar charts built from plain `<div>`s (a label, a track, a
     proportional fill, a value — like `.bar-row/.bar-track/.bar-fill`): "What You
     Wanted" (intent categories inferred from my prompts) and "Top Tools Used"
     (top tools by invocation count; note failures).
  4. "Impressive Things You Did" — an intro + 3 standout workflows (title + description)
     from my most successful sessions (low failure rate, high tool volume).
  5. "Where Things Go Wrong" — an intro + 3 friction categories, color-coded and each
     with 2 concrete examples grounded in real sessions (cite session ids + error
     categories). Separate Kiro-side failures (wrong approach, over-engineering) from
     user-side (unclear ask, empty sessions) and infrastructure (auth, 403s, timeouts).
  6. "Features to Try" — 3 Kiro features (Custom Agents, Hooks, MCP Servers, Skills, …):
     name, one-liner, why it fits my patterns, and a runnable example.
  7. "New Usage Patterns" — 3 patterns: title, suggestion, detail with real numbers from
     the stats, and a copyable prompt (in a `<code>` block).
  8. "On the Horizon" — intro + 3 opportunities: title, what's possible, how to try, and
     a copyable prompt for an ambitious/autonomous Kiro workflow.
  9. A fun ending banner: a headline + detail describing one memorable moment inferred
     from my sessions, light humor but factually accurate.

## OUTPUT RULES
- Voice: {{VOICE}}
- Every behavioral claim needs support from at least one real session (cite the
  session id); prefer two. Quote my actual directives verbatim where illustrative
  (via get_user_prompts).
- Clearly attribute cause: "Kiro did X" vs. "you did X" vs. "infrastructure failed".
- HTML-escape all text derived from my prompts/session data (`&`, `<`, `>`, quotes).
- The At a Glance box must be consistent with the detailed sections.
- The finished HTML file is the only deliverable.