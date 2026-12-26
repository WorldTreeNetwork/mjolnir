# Named publications

A project can keep its nonsecret publication settings in `mjolnir.toml`. Put
the project name first after the action, and run the command from the directory
that holds the file. Parent directories are not searched.

```toml
[publish.edgebox]
name = "edgebox-image"
namespace = "<owner namespace fingerprint>"
authority = "release/authority-1"

[publish.edgebox.artifacts]
image = "dist/*.img.xz"
checksum = "dist/*.img.xz.sha256"
manifest = "dist/*.img.xz.manifest"
```

```sh
mj publish plan edgebox --offline -i "file:$ci_key" \
  --version "$version" --build "$build" --commit "$commit"
mj publish release edgebox --execute -i "file:$ci_key" \
  --version "$version" --build "$build" --commit "$commit" \
  --ingest "$ingest_origin" --public "$read_origin"
mj publish renew edgebox --execute --check -i "file:$ci_key" \
  --build "$build" --commit "$commit" \
  --ingest "$ingest_origin" --public "$read_origin"
mj publish rollback edgebox --execute --confirm-lower-build \
  --release-id "$release_id" -i "file:$ci_key" \
  --build "$old_build" --commit "$old_commit" \
  --ingest "$ingest_origin" --public "$read_origin"
```

Without a project name, the commands work as described in [BLOB.md](BLOB.md).

## Settings

| Key | Publisher option | Required |
| --- | --- | --- |
| `name` | `--name` | Here or on the command line |
| `namespace` | `--namespace` | Here or on the command line |
| `authority` | `--authority` | Here or on the command line |
| `artifacts.image` | `--image` | For plan and release |
| `artifacts.checksum` | `--checksum` | For plan and release |
| `artifacts.manifest` | `--record` | For plan and release |

`authority` is the signed public record, not a key. Renew and rollback do not
read the artifact files.

Any other key in the section is an error. The signer, version, build, commit,
origins, release ID, `--confirm-lower-build` and `--execute` come from the
command line only. An option that is set in both places is also an error. The
command line does not override the file.

Review changes to this section as you would release code. It selects the
namespace and the files that your signer approves.

## Paths

- Paths are relative to the project directory. Absolute paths and `..` are
  refused.
- Symlinks are refused for `mjolnir.toml`, the files and the directories
  between them and the project directory.
- An artifact basename may use `*` and `?`. It must match exactly one entry.
  Hidden files match only a pattern that starts with a dot. `authority` takes
  no wildcards.

The publisher checks the files again when it opens them. It also requires the
checksum and manifest to be named after the image, with `.sha256` and
`.manifest` added.

Expansion reads local files only. Without `--execute`, plan and release stay
offline as before.
