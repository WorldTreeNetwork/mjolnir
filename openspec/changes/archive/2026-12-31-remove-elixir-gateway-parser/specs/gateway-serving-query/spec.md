# gateway-serving-query

Delta of `remove-elixir-gateway-parser`. The capability is created by
`add-gateway-serving-query`, which is folded first. One requirement is
modified. Its first paragraph changes: "with the same code on the same
input" becomes "every condition ... on the same input"; one sentence names
how a backend is read; the two exhaustive comparisons with the earlier
controller are made for a check whose routes all carry an endpoint; and
one sentence says what holds for a check that carries none (second text,
2026-12-30). The paragraph "Excluded" and the four existing scenarios are
that change's text, unchanged. Two scenarios are added. The stop in the
scenario "Confirmed by the gateway where the marker would have been late"
is that of a check whose routes carry an endpoint; with a check that
carries none the publication is confirmed and the VM is kept, as the last
scenario says (third text, 2026-12-30). Design:
[`design.md`](../../design.md), D4, D5, D6.

## MODIFIED Requirements

### Requirement: A stop needs every condition the earlier controller needed
<!-- base: 9395a7e979f2ae2a9626a8d8bfb03a54831ec9d2 openspec/specs/gateway-serving-query/spec.md -->
The controller SHALL decide the stop of a deploy's previous VM where the controller of commit `87eec25f` decides it, in the deploy's process and under the same lock, and SHALL evaluate every condition of that controller on the same input: the body of the publication's `config check`, the registry count and epoch read last, and the registered process compared immediately before the stop is sent. Where supplied, the endpoint of a route in that body SHALL be the one the gateway's loader parsed, compared as design D4 and D5 say; a route without one is judged by design D4. A stop SHALL NOT be sent unless every one of those conditions holds. For a check whose routes all carry an endpoint, three things SHALL differ from that controller and nothing else: the evidence on which a publication counts as applied by the gateway, one added condition before the stop, and a route whose address is written with the scope id zero, which is compared as the address it is; and with the setting `off`, and whenever a publication is confirmed by inference, only the third SHALL differ. For a check whose routes carry no endpoint, which is the check of a gateway binary older than this change, the previous VM of an app with a routed domain SHALL be kept, however the publication was confirmed and under every value of the setting (design D6).

Excluded. This requirement and the next do not promise that no sequence of events can stop a VM that is still routed. They do not cover: any change of the gateway's table after the instant that the answer to the question before the stop describes; a later publication of the controller that changes what is served while a stop is decided; a domain edit that read the app's row before the deploy and writes afterwards, and its authorisation; a certificate install that writes an older base file back; a stop that was sent and not seen to finish, which may take effect later (all owned by bead `mjolnir-08hs.9`); a VM that an operator adopts before the deploy that created it has committed (bead `mjolnir-k9rm`); a kept VM, which nothing stops later (bead `mjolnir-migo`); who wrote `applied-config` when a publication is confirmed by inference (node `mjolnir-08hs.7`); a listener inherited from a process that has died; an app without a domain, whose previous VM is stopped at once as before; the health of the new VM, connections opened under an earlier table, and the reuse of an address.

#### Scenario: Every keep of the earlier controller
- GIVEN each case of the earlier controller's cutover tests in which a deploy that displaced a VM of an app with a routed domain keeps that VM, other than the case of a marker that is late
- WHEN the same case runs with the publication confirmed by inference, and again with it confirmed by the gateway
- THEN the previous VM is kept in both

#### Scenario: A route to port 0 keeps the previous VM, as before
- GIVEN a gateway configuration that holds a route of another name to another address on port 0
- WHEN an app is redeployed and its publication is confirmed, by the gateway and again by inference
- THEN the previous VM keeps running in both, as it does with the controller of `87eec25f`

#### Scenario: The registered process changes just before the stop
- GIVEN a deploy whose every other condition holds and whose question to the gateway was answered in its favour
- AND the VM registry has restarted, so that the previous VM's process is no longer the registered one
- WHEN the deploy comes to send the stop
- THEN nothing is sent and the previous VM keeps running

#### Scenario: Confirmed by the gateway where the marker would have been late
- GIVEN a gateway that applies the file at once and writes `applied-config` only after the publication's deadline
- WHEN a redeploy publishes its route and the gateway answers
- THEN the publication is confirmed and the previous VM is stopped
- AND with the setting `off` the same case keeps the previous VM

#### Scenario: A scope id written as zero
- GIVEN a gateway configuration that holds a route of another name to `[fe80::1%0]:80`
- WHEN an app is redeployed and its publication is confirmed
- THEN the previous VM is stopped when every other condition holds
- AND with a scope id that is not zero in that route the previous VM keeps running

#### Scenario: An earlier gateway binary, under every setting
- GIVEN a gateway binary whose check prints no endpoint, and a deploy whose every condition would hold with the controller of `87eec25f`
- WHEN the app is redeployed with the setting unset, and again with the setting `off`
- THEN the publication is confirmed in both
- AND the previous VM keeps running in both
