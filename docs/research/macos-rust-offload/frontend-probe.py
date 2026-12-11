"""Local isolated frontend smoke probe; no install, SDK, signing, or remote service."""
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

root = Path(__file__).resolve().parent
source = root.parents[3] / 'identikey-desktop'
records = []
with tempfile.TemporaryDirectory(prefix='frontend-probe-', dir=root) as tmp:
    dest = Path(tmp)
    for name in ('src', 'static', 'node_modules'):
        shutil.copytree(source / name, dest / name, symlinks=True)
    for name in ('package.json', 'bun.lock', 'svelte.config.js', 'vite.config.js', 'tsconfig.json'):
        shutil.copy2(source / name, dest / name)
    for script in ('check', 'build'):
        try:
            result = subprocess.run(['bun', 'run', script], cwd=dest, capture_output=True, text=True, timeout=60)
            records.append({'command': 'bun run ' + script, 'exit': result.returncode, 'stdout': result.stdout, 'stderr': result.stderr})
        except subprocess.TimeoutExpired:
            records.append({'command': 'bun run ' + script, 'timeout_seconds': 60})
    files = sorted(p.relative_to(dest / 'build').as_posix() for p in (dest / 'build').rglob('*') if p.is_file())
    records.append({'build_file_count': len(files), 'has_index_html': 'index.html' in files, 'build_bytes': sum(p.stat().st_size for p in (dest / 'build').rglob('*') if p.is_file())})
(root / 'frontend-probe-results.json').write_text(json.dumps(records, indent=2) + '\n')
print(json.dumps([{k: v for k, v in record.items() if k not in ('stdout', 'stderr')} for record in records]))

raise SystemExit(0 if all(record.get('exit', 1) == 0 for record in records if 'command' in record) else 1)
