# gateway-certs

Delta of `remove-elixir-gateway-parser`. The capability's purpose already
says that the gateway is the only judge of its configuration; these
requirements make that true of every value the controller compares. Each
rule is stated in [`design.md`](../../design.md) and cited here by number.

## ADDED Requirements

### Requirement: The offline check gives each route's endpoint as parsed
`mjolnir-gateway config check --json` SHALL print, for every route, the endpoint its loader parsed, in the representation of the serving socket's answer, and SHALL leave every other field and the version number as they are (design D3).

#### Scenario: One address, two spellings
- GIVEN a route whose backend is written `[::ffff:10.0.0.2]:3000`
- WHEN the configuration is checked
- THEN that host has `backend` as written and `tcp` with the address `10.0.0.2` and the port `3000`

#### Scenario: A unix route and an alias
- GIVEN a route to `unix:/run/mjolnir-call/ingress.sock` and an alias of another name
- WHEN the configuration is checked
- THEN the route has `unix` with that path and no `tcp`
- AND the alias has neither

#### Scenario: The check and the running gateway agree
- GIVEN a gateway serving a configuration
- WHEN the same files are checked
- THEN every declaration has the same endpoint in the check and in the gateway's answer

#### Scenario: The controller of the release before
- GIVEN the controller release that was live before this change
- WHEN it publishes a route with this gateway installed
- THEN the publication is confirmed as before

### Requirement: The controller holds no parser of the gateway's configuration
The controller SHALL NOT parse the gateway's configuration language, and every class, apex, address, port and socket path that it derives from gateway configuration SHALL come from the gateway binary or the running gateway; what counts as parsing, and what does not, is design D1, and the apex list of a controller without a gateway is design D7. (Second text, 2026-12-30.)

#### Scenario: A route under a nested apex
- GIVEN the apexes `example.com` and `team.example.com` and a route `shop.team` under `example.com`
- WHEN the controller is asked the class of `shop.team.example.com`
- THEN the answer is the gateway's, `local`

#### Scenario: A second declaration under another spelling
- GIVEN the controller's route for `app.example.com` at `10.0.0.2:3000`
- AND a hand-written route for the same name whose backend is `[::ffff:10.0.0.2]:3000`, saved after the publication's first check of the files
- WHEN the controller checks its candidate
- THEN the name is not contested, because the gateway gives both the same endpoint

#### Scenario: An earlier gateway binary
- GIVEN a gateway binary that prints no endpoint, installed under this controller
- WHEN an app is redeployed
- THEN its route is published and confirmed
- AND the previous VM keeps running, and the log says the check was untyped (design D6)

#### Scenario: A body that is half typed
- GIVEN a check of the candidate, before it is put in place, in which one route has an endpoint and another has none
- WHEN the controller reads it
- THEN the body is refused as unreadable and the published file is unchanged

### Requirement: Without an answer there is no class
When the gateway binary gives no answer for a hostname, the controller SHALL refuse the operation that asked, and SHALL NOT assume any class (design D6, D7).

#### Scenario: A controller without a gateway
- GIVEN route publication is disabled and no gateway binary is configured
- WHEN a certificate is requested for a site alias on the path without the certificate store
- THEN the answer is `503 gateway_config_unreadable` and no process is started
- AND admission of an app domain still uses the controller's configured apexes

#### Scenario: The binary times out
- GIVEN a gateway binary that does not answer within its limit
- WHEN a caller sets an app domain
- THEN the answer is `503 gateway_config_unreadable` and the registry is unchanged
