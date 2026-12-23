## MODIFIED Requirements

### Requirement: Callers speak the door, never B2

A caller SHALL put and get guest blobs only through the door, which SHALL
be the only service that holds B2 credentials for the guest bucket.
Managed objects SHALL go only through the managed service, with a
different bucket and credentials. Neither service SHALL hold a credential
for the other's bucket. A change that gives a Taskmaster process, a guest
image, a CI job or a browser B2 keys SHALL be rejected.

#### Scenario: Taskmaster uploads an attachment

- GIVEN a Taskmaster host with an attachment to store
- WHEN it writes the object
- THEN it HTTP PUTs to the door
- AND it does not hold a B2 application key

#### Scenario: B2 keys appear in the app VM

- GIVEN a change that injects B2 credentials into Taskmaster
- WHEN it is reviewed
- THEN it is rejected against this requirement

#### Scenario: Each key is tried on the other bucket

- GIVEN the guest door key and the managed service key
- WHEN each is used to list, read and write the other bucket
- THEN B2 refuses every operation

### Requirement: First face is HTTP on the Sites blob routes

The guest door SHALL expose:

```
PUT  /storage/blob/b3/{hash}
PUT  /storage/blob/b3/{hash}.obao
GET  /storage/blob/b3/{hash}
GET  /storage/blob/b3/{hash}.obao
HEAD /storage/blob/b3/{hash}
```

`{hash}` SHALL be the base58 Blake3 of the stored bytes. A parallel
`/blob/put` or Taskmaster-only path to guest objects SHALL be rejected.
Managed ingest SHALL use the separate authenticated listener defined by
`blob-publications` and SHALL NOT be added to the guest door. Large
objects SHALL NOT be transferred via `deliver_message`.

#### Scenario: PUT then GET

- GIVEN the door is running
- WHEN a client PUTs bytes whose Blake3 is `{h}` to
  `/storage/blob/b3/{h}`
- AND the door has accepted
- THEN GET `/storage/blob/b3/{h}` returns those bytes

#### Scenario: GiB via Mjolnir message

- GIVEN a change that sends blob bodies through `deliver_message`
- WHEN it is reviewed
- THEN it is rejected against this requirement

#### Scenario: Managed ingest is sent to the guest door

- GIVEN a signed upload intent for managed storage
- WHEN a client sends it to an ingest path on the guest door
- THEN the door returns `404`
- AND it stores nothing
