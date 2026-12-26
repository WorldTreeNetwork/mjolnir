# Signing keys

Every command that signs, and `public`, needs exactly one key. Both
`mjolnir-blob-publish` and `mjolnir-blob-authority` accept these forms:

| Flags | Key |
|---|---|
| `--key-file PATH` | Seed file. For the publisher and `public` |
| `--owner-key-file PATH` | Seed file. For owner commands that sign a record |
| `-i NAME`, `--identity NAME` | Named identity in the ikey wallet. `wallet:NAME` is the same |
| `-i file:PATH` | Seed file, through the ikey resolver |

The same key gives the same record and signature from each form.

- `--wallet PATH` selects the wallet for `-i`. Without it, the tool uses
  `IDENTIKEY_WALLET`, then the ikey default. The variable has no effect on a
  key file.
- `--non-interactive` fails instead of asking for a wallet password. Use it in
  CI.

## Rules

- No key, two keys, an empty name, or `--wallet` without `-i` is an error.
- A name that is missing or cannot be opened is an error. The tool does not try
  the active identity, another wallet or a file with that name. `-i owner.key`
  is a wallet name; `-i file:owner.key` is a file.
- The identity must be an Ed25519 key.
- The key gives no rights by itself. An owner command refuses a key that does
  not own `--namespace`. The publisher refuses a key that the authority does
  not list for exactly `upload`, `release` and `head`.
- The tool reads the wallet in its own process. It does not run `ikey`, and it
  does not print or export the secret key.

`renew` and `rollback` in the publisher do not open the key without
`--execute`. `plan` opens it and signs a release, but uses no network.

## Names used by `ikey auth`

`mjolnir-blob-authority` accepts a second name for four commands. The flags and
checks are the same.

| `ikey auth` name | Command | Record |
|---|---|---|
| `new` | `first` | First authority of a namespace |
| `delegate` | `add-ci` | Next authority with one more CI key |
| `revoke` | `remove-ci` | Next authority without one CI key |
| `renew` | `extend` | Next authority with a later expiry |

`--profile blob-publication` is optional and is the only profile. It fixes the
name `edgebox-image` and the three CI rights. No flag makes them wider.

`mjolnir-blob-authority renew` extends an authority. `mjolnir-blob-publish renew`
signs a new head. They are different records.

## Example with wallet identities

The owner wallet stays on the offline machine. Make each public file on the
machine that holds that identity, and move only the public file.

```sh
mjolnir-blob-authority public --role owner -i edgebox-owner --out owner.pub
mjolnir-blob-authority public --role ci -i edgebox-ci --out ci-1.pub

mjolnir-blob-authority new -i edgebox-owner --namespace "$NS" \
  --ci-public ci-1.pub --authority-days 365 --ci-days 180 --out authority-1
```

`ikey identity public edgebox-ci --role ci -o ci-1.pub` writes the same kind of
file. `--ci-public` accepts it. It refuses an owner export, which is the default
role there.

`$NS` is the `namespace` value in `owner.pub`. Follow [OFFLINE.md](OFFLINE.md)
for the full procedure.
