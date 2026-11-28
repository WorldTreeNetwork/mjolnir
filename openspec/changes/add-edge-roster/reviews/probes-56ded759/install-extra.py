"""Review-only overlays in a disposable exact-56ded759 archive, never the checkout."""
from pathlib import Path
import subprocess
import sys
here = Path(__file__).resolve().parent
root = Path(sys.argv[1]).resolve()
subprocess.run([sys.executable, str(here.parent / 'probes-517e03d/install-rust-probes.py'), str(root)], check=True)
p = root / 'native/mjolnir_relay/tests/review_roster.rs'
s = p.read_text()
s = s.replace('assert!(!result.contains("absent"),"{result}");', '''assert!(result.contains("absent"),"restart absent missing: {result}");
    let mut restart=result; if !restart.contains("event: present") { restart += &read_until(&mut stream,"event: present",Duration::from_secs(1)).await; }
    assert!(restart.contains("event: present"),"restart present missing: {restart}");''')
p.write_text(s)
for source, extra in [('roster.rs', 'queue-probes.rs'), ('edge_http.rs', 'watcher-probes.rs')]:
    with (root / 'native/mjolnir_relay/src' / source).open('a') as f:
        f.write((here / extra).read_text())
