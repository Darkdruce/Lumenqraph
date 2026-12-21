#!/usr/bin/env python3
"""Ensure every Prometheus runbook URL resolves to a heading in monitoring/README.md."""
from pathlib import Path
import re
import sys

rules = Path('monitoring/prometheus_alerts.yml').read_text(encoding='utf-8')
readme = Path('monitoring/README.md').read_text(encoding='utf-8')
urls = re.findall(r'runbook_url:\s*["\']?[^\s"\']+#([^\s"\']+)', rules)
headings = re.findall(r'^#{1,6}\s+(.+?)\s*#*$', readme, flags=re.MULTILINE)

def slug(value: str) -> str:
    value = value.lower().replace('&', 'and')
    return re.sub(r'[^a-z0-9 -]', '', value).replace(' ', '-')

available = {slug(heading) for heading in headings}
missing = sorted(set(urls) - available)
if missing:
    print('Missing runbook headings for: ' + ', '.join(missing), file=sys.stderr)
    sys.exit(1)
print(f'Validated {len(urls)} runbook anchors.')
