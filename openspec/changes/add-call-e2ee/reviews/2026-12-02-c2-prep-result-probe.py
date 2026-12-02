"""Lightweight driver result-validation probe. NO browser, relay or Rust build.

Mocks only Playwright's boundary; executes the checked-in drive.mjs unchanged.
The deliberately wrong native identity must never be accepted as I2 evidence.
"""
import json
import os
from pathlib import Path
import subprocess
import tempfile

root = Path(__file__).resolve().parents[4]
driver = root / "clients/call-crypto/browser/drive.mjs"
with tempfile.TemporaryDirectory(prefix="c2-review-result-") as tmp:
    p = Path(tmp)
    module = p / "node_modules/playwright"
    module.mkdir(parents=True)
    module.joinpath("index.mjs").write_text('''
const page = {
  on() {}, async goto() {}, async waitForFunction() {},
  async evaluate(fn) {
    const text = fn.toString();
    if (text.includes("window.error")) return undefined;
    if (text.includes("location.hash")) return "";
    if (text.includes("window.logs")) {
      if (process.env.PROBE_THROW === "1") throw new Error("post-result publisher failure");
      return [];
    }
    throw new Error("unexpected evaluate " + text);
  }
};
const browser = {version: () => "MOCK-no-browser", async close() {},
  async newContext() {return {async newPage() {return page;}}}};
export const chromium = {async launch() {return browser;}};
export const firefox = {async launch() {return browser;}};
''')
    subprocess.run(["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt",
                    "ec_paramgen_curve:P-256", "-nodes", "-keyout", str(p / "key.pem"),
                    "-out", str(p / "relay.pem"), "-days", "13", "-subj", "/CN=localhost",
                    "-addext", "subjectAltName=DNS:localhost,IP:127.0.0.1"],
                   check=True, capture_output=True)
    p.joinpath("relay.txt").write_text("127.0.0.1:12345")
    p.joinpath("alice.tok").write_text("dummy-token")
    p.joinpath("native-read-browser.json").write_text(json.dumps({
        "path": "not-alice/not-this-opaque/not-this-epoch",
        "decodedFrames": 20, "manifest": ["codec:avc1.42001e"]}))
    env = dict(os.environ, PW=tmp, PWFF=tmp, TRUST="normal")
    result = subprocess.run(["node", str(driver), tmp, "i2native"], env=env,
                            text=True, capture_output=True, timeout=10)
    print("wrong native identity / pre-existing JSON: exit", result.returncode)
    print(result.stdout.strip())
    assert result.returncode == 0, result.stderr
    assert '"ok":true' in result.stdout
    env["PROBE_THROW"] = "1"
    result = subprocess.run(["node", str(driver), tmp, "i2native"], env=env,
                            text=True, capture_output=True, timeout=10)
    print("publisher evaluation throws: exit", result.returncode)
    assert result.returncode == 1, result.stdout + result.stderr
    print("ordinary thrown error fails closed before ok is assigned")
