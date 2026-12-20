# Safeguard refusals

When a request trips Anthropic's real time cyber safeguard, the API
returns `invalid_request` with a `[cyber]` message before Claude runs.
On legitimate work this is a false positive, and today Horadric handles
it worst exactly where it happens most: inside a subagent.

## What happened

An orchestrator session spawned a background subagent to pull device
unlock steps out of public, MIT and Apache licensed GitHub repositories,
for a human rooting their own Echo Dot. The subagent's request carried
the bootrom exploit sequence verbatim, the safeguard flagged it `[cyber]`,
and the subagent died. A parallel subagent without the exploit text ran
fine. The human saw a task that simply never finished, with no reason and
no recourse.

The unfairness is not that a request was refused. It is that the refusal
was **silent, unattributed, and dead ended**, on a prompt that was safe.

## The gap in the code

Main loop refusals are already seen. In the Folio stream an API error on
an `assistant` line is caught by `fn api_error` (`folio/mod.rs:1489`) and
becomes `Notice::ApiError { kind: "invalid_request", text }`
(`folio/mod.rs:233`, titled by `api_error_title` at `folio/mod.rs:242`).
The terminal path raises a `StopFailure` hook, classified to a tile label
by `failure_words` (`session.rs:88`).

Subagent refusals are seen by nothing. Subagent stream lines route to
`fn subagent` (`folio/mod.rs:2116`), which handles only text, tool_use and
tool_results, and never calls `api_error` or `result`. And
`Session::apply` short circuits every subagent event before the phase
machine (`session.rs:535`). A failed subagent just drops out of
`subagent_types` (`session.rs:909`); its `ModAgent.status` can be `failed`
(`event.rs:154`) but no reason is kept. The subagent transcript is also
excluded from memory on purpose (`service.rs:368`, the `agent_id` guard).

So the case that actually bit us is the one case Horadric is blind to.

## What Horadric will not do

These are the boundary, not open questions.

- It will not disable or suppress the safeguard. The classifier runs
  server side on the API. A client layer cannot switch it off.
- It will not evade it. Chunking content to slip under the classifier, or
  rephrasing to hide intent, is detection evasion. We do not build that,
  and it is not what unblocks legitimate work anyway.
- It will not switch models to dodge it. The safeguard is endpoint level,
  not model level. The orchestrator picking Opus 4.8 neither caused the
  block nor could have avoided it by choosing another model.
- Some refusals are correct and must stay refused. Nothing here is meant
  to get disallowed content through. It is meant to make a *false*
  positive visible, fair and appealable.

The win is a fair system, not an invisible classifier.

## The four parts

### 1. See it

Catch the refusal on both paths, including the subagent one.

- Stream, main loop: already caught in `api_error`. Add a classifier that
  recognises a safeguard refusal: `kind == "invalid_request"` and the text
  carries the `[cyber]` marker. Keep whatever the error payload holds, best
  effort: the kind, the full text, and any `req_` / `msg_` ids present in
  it (the human's report had both, so the CLI surfaces them somewhere;
  capture what is there rather than promise a field).
- Stream, subagent: teach `fn subagent` (`folio/mod.rs:2116`) to notice an
  `assistant` line that carries an API error, with the same shape
  `api_error` reads, and raise a subagent scoped notice instead of
  dropping it. This is the core fix. It is the difference between a task
  that vanishes and one that explains itself.
- Terminal / StopFailure: add the sibling arm (see part 2). Note the
  subagent short circuit at `session.rs:535` means a subagent StopFailure
  never reaches the phase machine, so the stream notice above is the
  reliable surface for the subagent case; StopFailure covers the main loop.

### 2. Name it

A safeguard refusal is its own state, never "something went wrong".

- Tile label: add an arm to `failure_words` (`session.rs:88`), e.g.
  `"safeguard"` to `"safeguard refused"`, and the matching arm to
  `api_error_title` (`folio/mod.rs:242`) for the stream path. The one line
  under the tile carries the short reason.
- Folio notice: a distinct `Notice` variant (or a tagged `ApiError`) so the
  Folio shows "Request refused by the cyber safeguard" with the captured
  text and ids, not the generic refusal title.
- Quest: when the refusal happened inside a quest, the quest becomes
  `Mark::Blocked` `[!]` (`tasks.rs:54`) with a reason line written through
  the existing blocked writer (`tasks.rs:1073`), and a `Wait::Outside`
  marker (`quest blocked --on-outside`, `tasks.rs:1994`) so the runner
  treats it as needing a human, not as a transient failure.

### 3. Don't thrash

- No auto retry of the same request. One hit, stop that path. A retry loop
  burns tokens and starts to look like probing, which is the opposite of
  what we want on safe work.
- One guided re run, offered not forced. Horadric may re run the same quest
  once with the reference not reproduce preamble (part 5) injected. This is
  not evasion: it changes the approach to a better one rather than resending
  the same payload or hiding it. If it trips again, stop and appeal.

### 4. Appeal it

The appeal is the real remedy for a false positive, so make it one step.

- On a safeguard refusal, assemble the report the human would otherwise
  write by hand: model id, the error kind and text, the captured `req_` /
  `msg_` ids, the subagent brief or prompt that tripped it, the session and
  quest it belonged to, the working directory, and a one line statement of
  context (own device, public and permissively licensed code, no third
  party). Save it as a file and open the support article in the browser
  pane so the human can file it. The article is
  https://support.claude.com/en/articles/14604842-real-time-cyber-safeguards-on-claude .
- Warriv fit: a safeguard blocked quest is exactly the kind of event Warriv
  wakes on (a blocked quest). When Warriv drives, it can be the one that
  assembles the draft and leaves it for the human, rather than the human
  finding a dead task.

## The real unblocker: reference, don't reproduce

Parts 1 to 4 make the block fair. This part is what keeps legitimate
reference work from tripping at all.

The subagent's request carried the exploit sequence verbatim. It did not
need to. For a human rooting their own device, the useful deliverable is a
runbook: the public repository by URL and commit, the exact commands to
invoke its scripts, and the hardware steps. The exploit internals belong
in the repository, where they are public and licensed, not retyped into a
Claude request.

So the convention, for security, firmware and exploit adjacent work:

> Cite public sources by URL and commit, and invoke their scripts. Do not
> reproduce exploit payloads, shellcode, or bootrom sequences verbatim in
> your messages. If the deliverable genuinely requires authoring such
> content, say so and stop.

This is provenance hygiene that happens to not trip the classifier on
reference work. It is not a bypass: if the task truly needs novel exploit
content authored, the convention does nothing and the block correctly
stands.

Reach, honestly stated:

- Horadric's own injected orchestration prompts (quest nudges, Warriv's
  wording, the guided re run of part 3) can carry the preamble directly.
- Claude spawned subagents are briefed by the orchestrator, not by
  Horadric, so there the lever is project guidance: the convention lives in
  the project's `CLAUDE.md` or a skill the orchestrator follows, and the
  guided re run injects it. Horadric documents and offers it; it does not
  enforce it inside a running agent.

## Open questions for the human

1. Is the guided re run (part 3) something Horadric should offer
   automatically on a safeguard block, or only when Warriv drives?
2. Where should the appeal draft land: a file beside the quest, the Folio,
   or straight into the browser pane with the article open?
3. Should the reference not reproduce convention be added to this project's
   `CLAUDE.md` now, as a general rule for this kind of work, or kept to the
   injected prompts until it proves itself?
