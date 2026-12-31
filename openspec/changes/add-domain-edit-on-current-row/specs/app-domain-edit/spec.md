# app-domain-edit (delta)

Second text, 2026-12-31. The rule, its order and its reasons are in [`design.md`](../../design.md), D1; the requirement names the decision and does not restate it.

**Rebased at the fold.** The pending requirement "A stop needs every condition the earlier controller needed" of `gateway-serving-query` lists, under "Excluded", "a domain edit that read the app's row before the deploy and writes afterwards, and its authorisation". This change closes that item; it is struck there when either change is folded.

## ADDED Requirements

### Requirement: A domain edit changes the registry row as it is, for whoever may change it then
Setting or removing an app's domain SHALL change only the domain and the time of the update of the app's registry row, as that row is at the moment of the write, and SHALL keep the service VM and every other field the row then has. It SHALL NOT write a service VM that it read earlier. The write SHALL be made only when the app policy allows the requesting actor that action on the row as it is at that moment; when it does not, or the row does not exist, the request SHALL fail as an app that is not found, and no row SHALL be created. A successful write SHALL count as a write that names the row's service VM. A write that fails SHALL leave the row and that count as they were. (Design D1.)

#### Scenario: A domain edit that began before a deploy
- GIVEN a domain edit has read the app's row, which names VM A
- AND a deploy then replaces A with B, is confirmed, and stops A
- WHEN the domain edit writes
- THEN the row names B with the new domain
- AND the count of A is unchanged and the next publication has no route to A

#### Scenario: A domain removal that began before a deploy
- GIVEN a domain removal has read the app's row, which names VM A
- AND a deploy then replaces A with B, is confirmed, and stops A
- WHEN the removal writes
- THEN the row names B without a domain

#### Scenario: The app changed owner
- GIVEN a domain edit, and a domain removal, each authorised for the app's owner
- AND an operator's forced adoption gives the app another owner before either writes
- WHEN they write
- THEN each fails with the answer of an app that does not exist, and the row is unchanged

#### Scenario: The app is gone
- GIVEN a domain edit authorised for the app's owner, and the row is deleted before the edit writes
- WHEN it writes
- THEN it fails as not found and no row exists afterwards

#### Scenario: The operator and the two spellings of an owner
- GIVEN the operator on the unix socket, and an owner whose stored id is spelled in the other of its two forms
- WHEN each sets the domain of that owner's app
- THEN both succeed

#### Scenario: The other fields of the row
- GIVEN an app whose row holds a guest kind, a guest pin, an image digest and an image path
- WHEN its domain is set and then removed
- THEN those four fields, the service VM, the owner, the port, the release and the URL are as they were
- AND the count of the service VM was raised once by each edit

#### Scenario: The write fails
- GIVEN an app's row, and a registry that cannot write its file
- WHEN the domain is set
- THEN the request fails, and the row read back and the count of its service VM are as before
