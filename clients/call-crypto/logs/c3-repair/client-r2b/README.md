# Parent supersession recovery repair (.9.13)

The superseded publication fact remains true until a replacement publisher is
actually ready. A rejected startup therefore remains explicitly retryable. A new
publisher's authenticated observer can still supersede it during startup: the
per-publication lifetime guard prevents repeated retirement, rather than the
old generation's superseded flag. Resume checks that the new publisher still
exists before clearing the fact.

The page adapter exposes that independent fact. The resume button reads it on
every state update instead of comparing only the latest transport-state string;
while resuming the action is disabled. A reconnect therefore cannot hide recovery
for a still-superseded publisher.

Local Node and Bun session suites pass 56/56. Genuine page strict tsc 6.0.3 passes
against the existing verified pinned workspace. The initial invocation omitted
MOQ_ROOT and refused before checking; types.log is the corrected invocation.
The new failed-resume regression fails against the prior committed core on its
pending-state assertion (old-order.log). The reconnect test protects the already
correct independent core fact; the UI's use of that fact is a source change and
was not newly exercised in a browser. No overall runner, artifact rebuild,
Framework or browser acceptance is claimed. Fresh narrow review remains owed.
