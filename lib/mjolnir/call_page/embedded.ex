defmodule Mjolnir.CallPage.Embedded do
  @moduledoc """
  The release's call page: `priv/call` as staged before `mix compile` by
  `scripts/build-release.sh` from an explicit verified artifact
  (`clients/call-crypto/scripts/artifact.py stage`), bound into this module at compile time
  (`Mjolnir.CallPage.Bound`). Absent when the release was built without an artifact.
  """
  use Mjolnir.CallPage.Bound, dir: Path.join([__DIR__, "..", "..", "..", "priv", "call"])
end
