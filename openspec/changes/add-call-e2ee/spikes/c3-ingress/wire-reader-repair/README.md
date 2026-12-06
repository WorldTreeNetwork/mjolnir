# Parent wire-reader repair of review 7436a0ee

The test reader retains unparsed bytes per socket across exchanges. Closure
requires an empty retained buffer and an actually observed {:error, :closed}.
Once EOF was observed while waiting for an absent pipelined response, it is
remembered: a later recv can return :enotconn, which is not treated as new proof.
Timeout and other receive errors are failures, never an invented :closed.
Parser-400 first/later/pipelined cases all require real close with no residual
bytes; the pipelined tail requires the observed close marker. CL+TE and conflicting
repeated Content-Length controls now exercise parser refusal and trailing requests.

Two new controls fail against only the old helper restored in a scratch copy:
coalesced extra 200 after expected 404 was discarded; idle recv timeout did not
raise. They pass in the current 43-test invocation, as do all parser/tail cases.
The current run is **42/43, not green**: the existing permission-setup test expects
a non-member group assignment to fail, but startup succeeds on this Mac. The same
single test fails from an unmodified HEAD test file (permission-baseline.txt).
That custody-control issue is separate follow-up; it is not waived. No production
code changed, Linux custody or real gateway integration ran in this parent fix.

An initial repaired reader incorrectly requested a second EOF after consuming one;
its :enotconn failure led to retaining the actual first EOF observation. That
intermediate run is not counted as passing. Current source is the reviewed candidate;
raw current, old-helper controls and unmodified permission-test receipts are retained.
