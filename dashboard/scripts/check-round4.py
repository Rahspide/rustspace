"""Run with dev :3888, demo API :17788 and MCP-generated demo recordings."""
import json
from pathlib import Path
from urllib.request import urlopen
from playwright.sync_api import sync_playwright

OUT = Path('/tmp/opencode/rustspace-qa/round4')
OUT.mkdir(parents=True, exist_ok=True)
runs = json.load(urlopen('http://127.0.0.1:17788/api/v1/workflows'))['items']
assert len(runs) >= 2
with sync_playwright() as p:
    browser = p.chromium.launch(executable_path=str(next((Path.home()/'.cache/ms-playwright').glob('chromium-*/chrome-linux64/chrome'))), args=['--no-sandbox'])
    context = browser.new_context(viewport={'width':390,'height':844})
    context.add_init_script("localStorage.setItem('rustspace-lang','en');localStorage.setItem('rustspace-theme','dark')")
    page = context.new_page()
    errors = []
    page.on('pageerror', lambda error: errors.append(str(error)))
    page.goto('http://127.0.0.1:3888/skills/not-a-real-skill')
    page.get_by_role('alert').wait_for()
    assert page.get_by_role('alert').inner_text() == 'Skill not found'
    assert 'Request failed' not in page.locator('body').inner_text()
    page.screenshot(path=str(OUT/'skill-404-en-dark.png'),full_page=True)
    with page.expect_response(lambda response: '/skills/not-a-real-skill' in response.url):
        page.get_by_role('button',name='Retry',exact=True).click()
    page.get_by_role('alert').wait_for()
    page.goto('http://127.0.0.1:3888/skills')
    page.wait_for_load_state('networkidle')
    page.locator('input[type=search]').fill('no-skill-matches-round4')
    page.get_by_text('Try another query or clear the search.',exact=True).wait_for()
    page.screenshot(path=str(OUT/'empty-search-en-dark.png'),full_page=True)
    page.goto('http://127.0.0.1:3888/workflows/'+runs[0]['id']+'/trace')
    page.wait_for_load_state('networkidle')
    assert page.locator('.trace-start-date').count()==1
    assert page.locator('.trace-metric').first.locator('.trace-metric-hint').count()==0
    assert not page.evaluate('document.documentElement.scrollWidth > innerWidth')
    page.screenshot(path=str(OUT/'trace-en-dark.png'),full_page=True)
    assert not errors, errors
    context.close()
    context = browser.new_context(viewport={'width':1280,'height':800},device_scale_factor=2)
    context.add_init_script("localStorage.setItem('rustspace-lang','en');localStorage.setItem('rustspace-theme','dark')")
    page=context.new_page();page.goto('http://127.0.0.1:3888/workflows/'+runs[0]['id']+'/trace');page.wait_for_load_state('networkidle')
    page.screenshot(path=str(OUT/'trace-1280-en-dark.png'))
    page.screenshot(path=str(Path(__file__).resolve().parents[2]/'docs/assets/trace.png'))
    context.close();browser.close()
print('PASS: localized 404 + Retry, empty search copy, single trace start date, no page errors; 3 mobile states and 1280×800 DPR2 trace captured.')
