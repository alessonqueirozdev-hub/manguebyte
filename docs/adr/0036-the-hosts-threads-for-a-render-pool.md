# ADR 0036: The host's threads for a render pool

Status: accepted, 2026-12-22

## Context

ADR 0015 gave plugins a pool of worker threads and, in decision 9, a way to
offer a block to other threads first: `RenderPool::run_with(count, request)`
and `Helper::help`. CLAP's `thread-pool` extension is such a thing: the
plugin calls the host's `request_exec(num_tasks)` from `process`, the host
runs the plugin's `exec(task_index)` on its own threads, and returns when
they are done. The extension was not offered, because two things were
missing:

- `exec` is called on the host's threads while `process` holds the plugin
  (`&mut`), so the wrapper cannot reach the plugin from `exec`. It needs
  something the plugin handed over beforehand.
- `process` is inside the plugin, where `run_with` is called; the plugin
  needs a way to reach the host's `request_exec`.

JUCE has no equivalent: its `ThreadPool` is the plugin's own, and no
wrapper lends the host's threads to a processor.

## Decision

**1. `HostThreads`, a link made with the plugin.** A cloneable handle in
`manguebyte-plugin`, holding two things behind an `Arc`:

- the helper: what a thread the host lends does, set by the plugin from
  `prepare` (`set_helper(move || helper.help())`, with the `Helper` of its
  pool) and cleared with `clear_helper`;
- the request: what asks the host for threads, set once by the wrapper
  (`attach`). It is called with the link itself as its second argument,
  so a host that runs the tasks through `exec` needs no copy of the link:
  a clone captured inside the request would be stored in the link it
  belongs to, and neither would ever be freed (Miri found it in the first
  version's example).

**2. The plugin offers it, the wrapper asks once.** `Plugin::host_threads`
returns `Option<HostThreads>`, `None` by default. A wrapper calls it once,
when the plugin is made, as it does `voice_info`, and keeps the link in the
instance, where the host's threads reach it without touching the plugin.
A plugin that returns `None` pays nothing.

**3. In `process` the plugin passes the request to its pool:**
`pool.run_with(count, |helpers| threads.request(helpers))`. With no host
that lends threads, `request` answers `false` and the pool wakes its own
workers, exactly as before.

**4. CLAP.** In `init`, the wrapper looks up `clap.thread-pool` on the host
and, if it has `request_exec`, attaches a request that calls it. It offers
the plugin's `clap.thread-pool` only when the plugin returned a link, and
its `exec` calls `HostThreads::exec`, which runs the helper. `exec` takes
no lock it can wait for: it uses `try_read` on the helper's slot and does
nothing if the slot is being replaced, which happens in `prepare`, when the
host is not calling it. A panic in the helper is caught at the C boundary.

**5. Output does not change.** The jobs are the pool's, rendered whole by
one thread each and mixed in index order by the caller (ADR 0015 decision
3), so rendering them on the host's threads gives the bits it would on the
plugin's.

## Consequences

- A CLAP host's own thread pool runs a plugin's jobs, so the plugin does
  not add threads of its own beside the host's. In a host that has no pool
  nothing changes.
- The plugin API grew one method with a default; no plugin has to change.
- Only CLAP has such a host interface: VST 3, AU and LV2 give no threads to
  lend. The link is format-neutral, so a wrapper of another format could
  attach to it.
- `request` must be called from `process` on the audio thread, and not
  from the helper (CLAP forbids a request inside a request).

## Alternatives not taken

- **Handing the wrapper the pool's `Helper` directly.** `Helper<J>` is
  generic over the job type, which the wrapper does not know; a type-erased
  closure in a link avoids a generic parameter on `Plugin`.
- **Putting the request in `ProcessContext`.** It would change a `Copy`
  struct every processor builds, for a feature a few plugins use.
- **Calling `process` from `exec`.** Not what the extension means.
