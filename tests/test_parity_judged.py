#!/usr/bin/env python3
"""Run with python3 tests/test_parity_judged.py."""
import argparse
import contextlib
import importlib.util
import io
import json
import tempfile
from pathlib import Path
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('parity', Path(__file__).resolve().parents[1] / 'tools/parity.py')
parity = importlib.util.module_from_spec(spec)
spec.loader.exec_module(parity)

with tempfile.TemporaryDirectory(dir='/tmp/opencode') as tmp:
    tmp = Path(tmp)
    golden = tmp / 'golden.json'
    golden.write_text(json.dumps({'queries': [
        {'query': 'scored', 'candidates': [{'skill_id': 'yes', 'relevant': True}]},
        {'query': 'excluded', 'no_relevant': True, 'candidates': []},
    ]}))
    args = argparse.Namespace(golden=str(golden), endpoint='test', report=str(tmp / 'out.md'),
                              history_dir=None, keep=30, min_p1=74, min_p3=30,
                              min_p10=10, min_h10=98)
    def run(results):
        with patch.object(parity.Mcp, 'search', side_effect=results), contextlib.redirect_stdout(io.StringIO()):
            code = parity.cmd_judged(args)
        return code, json.loads((tmp / 'out.json').read_text())
    code, report = run([([{'name': 'yes'}], 10), ([], 5)])
    assert code == 0 and report['overall']['p10'] == 10 and report['overall']['excluded'] == 1
    code, report = run([([{'name': 'unknown'}], 10), ([], 5)])
    assert code == 2 and report['unjudged_ids'] == ['unknown']
    code, _ = run([([], 10), ([], 5)])
    assert code == 1
    code, _ = run([parity.McpError('offline'), ([], 5)])
    assert code == 2
print('judged checks passed')
