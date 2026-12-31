# app-domain-edit

What is built. Folded from
[`add-domain-edit-on-current-row`](../../changes/archive/2026-12-31-add-domain-edit-on-current-row/proposal.md)
on 2026-12-31 (node `mjolnir-08hs.28`). "Design" means its
[`design.md`](../../changes/archive/2026-12-31-add-domain-edit-on-current-row/design.md).
The stop of a previous VM, which relies on this rule:
[`gateway-serving-query`](../gateway-serving-query/spec.md). Certificates
for an app's domain: [`site-certs`](../site-certs/spec.md).

## Purpose

An app's custom domain is one field of its registry row. A deploy writes
the same row, with the VM that serves the app. An edit of the domain
changes that field of the row as it is at the write, after the app policy
has allowed it on that row, so it cannot put a replaced VM back, change
an app that got another owner meanwhile, or overwrite the stored record
of another app.

## Requirements

### Requirement: A domain edit changes the registry row as it is, for whoever may change it then
Setting or removing an app's domain SHALL change only the domain and the time of the update of the app's registry row, as that row is at the moment of the write, and SHALL keep the service VM and every other field the row then has. It SHALL NOT write a service VM that it read earlier. The write SHALL be made only when the app policy allows the requesting actor that action on the row as it is at that moment; when it does not, or the row does not exist, the request SHALL fail at the write as an app that is not found, and no row SHALL be created. The checks of the name that come before the write SHALL keep their answers and their order. The write SHALL NOT replace a stored record that is not that app's; the request then fails as a failed write, with an answer that names no other app. A successful write SHALL count as a write that names the row's service VM. A write that is refused or fails SHALL leave the stored record, the row and that count as they were, and SHALL NOT start a reconciliation. (Design D1.)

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
- THEN each fails with the complete answer of an app that does not exist
- AND the row, its stored record and the count of its service VM are unchanged, and no reconciliation is started

#### Scenario: The app is gone
- GIVEN a domain edit, and a domain removal, each authorised for the app's owner, and the row is deleted before either writes
- WHEN they write
- THEN each fails as not found and no row exists afterwards

#### Scenario: The app was created again by another owner
- GIVEN a domain edit, and a domain removal, each authorised for the app's owner
- AND the row is deleted and created again by another owner before either writes
- WHEN they write
- THEN each fails with the complete answer of an app that does not exist, and the new row is unchanged

#### Scenario: The operator, the two spellings of an owner, and a Sites actor
- GIVEN one app, with the operator on the unix socket and an owner whose stored id is spelled in the other of its two forms
- AND a second app whose stored owner is exactly the id of a Sites actor
- WHEN the operator and the owner each set the domain of the first app, and the Sites actor sets the domain of the second by a direct call of the registry operation
- THEN the operator and the owner succeed
- AND the Sites actor is refused as not found
- AND an HTTP request with a Sites token is refused before that, for its scope, as today

#### Scenario: The other fields of the row
- GIVEN an app whose row holds a guest kind, a guest pin, an image digest and an image path
- WHEN its domain is set and then removed
- THEN those four fields, the service VM, the owner, the port, the release and the URL are as they were
- AND the count of the service VM was raised once by each edit

#### Scenario: Two app names share one stored record
- GIVEN apps `Shop` and `shop` of two owners, whose one stored record holds `shop`
- WHEN the owner of `Shop`, or the operator, sets or removes the domain of `Shop`
- THEN the request fails as a failed write, with an answer that does not name `shop`
- AND the stored record, both rows and the counts of both service VMs are unchanged
- AND a registry started afterwards holds `shop` as it was
- AND setting the domain of `shop` succeeds

#### Scenario: A name that fails an earlier check
- GIVEN a former owner of an app sets a name that lies under no configured apex, and the request was authorised for that owner
- WHEN the app is given to another owner before the edit reads its row
- THEN the request fails with the answer of that name check, as it does today, and nothing is written
- AND when the app is deleted at that point instead, the request fails as not found, and nothing is written

#### Scenario: The app changed owner and another name holds its stored record
- GIVEN a domain edit, and a domain removal, each authorised for the owner of `Shop`
- AND before either writes, `Shop` is given to another owner, and an app `shop` then takes the stored record
- WHEN they write
- THEN each fails with the complete answer of an app that does not exist, and not as a failed write
- AND the stored record, both rows and the counts of both service VMs are unchanged

#### Scenario: The write fails
- GIVEN an app's row, and a registry whose write fails after its temporary file was written
- WHEN the domain is set
- THEN the request fails, and the stored record, the row read back and the count of its service VM are as before
