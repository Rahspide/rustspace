"""Visual QA fixes: requires dev :3888 and 38 demo skills / MCP recordings on :17788."""
import json
from pathlib import Path
from urllib.request import urlopen
from playwright.sync_api import sync_playwright

OUT = Path('/tmp/opencode/rustspace-qa/round2')
OUT.mkdir(parents=True, exist_ok=True)
def luminance(color):
    rgb = [int(color[i:i+2],16)/255 for i in [1,3,5]]
    rgb = [v/12.92 if v <= .04045 else ((v+.055)/1.055)**2.4 for v in rgb]
    return sum(v*w for v,w in zip(rgb,[.2126,.7152,.0722]))
ratios = [(luminance(bg)+.05)/(luminance('#526250')+.05) for bg in ['#FAFCF5','#F1F3E9']]
assert min(ratios)>=4.5
items=json.load(urlopen('http://127.0.0.1:17788/api/v1/skills?active_only=false'))['items']
runs=json.load(urlopen('http://127.0.0.1:17788/api/v1/workflows'))['items']
assert len(items)==38 and len(runs)>=2
with sync_playwright() as p:
    browser=p.chromium.launch(executable_path=str(next((Path.home()/'.cache/ms-playwright').glob('chromium-*/chrome-linux64/chrome'))),args=['--no-sandbox'])
    for theme in ['dark','light']:
        for lang in ['en','ru']:
            context=browser.new_context(viewport={'width':390,'height':844})
            context.add_init_script(f"localStorage.setItem('rustspace-theme','{theme}');localStorage.setItem('rustspace-lang','{lang}')")
            page=context.new_page();errors=[]
            page.on('pageerror',lambda e: errors.append(str(e)))
            page.on('console',lambda m: errors.append(m.text) if m.type=='error' else None)
            for name,url in [('detail','/skills/'+items[0]['skill_id']),('trace','/workflows/'+runs[0]['id']+'/trace'),('runs','/workflows'),('evolution','/evolution'),('placeholders','/skills')]:
                page.goto('http://127.0.0.1:3888'+url);page.wait_for_load_state('networkidle');page.locator('h1').wait_for()
                assert not page.evaluate('document.documentElement.scrollWidth > innerWidth')
                if name=='detail':
                    assert all(v.strip() for v in page.locator('.detail-summary .tag').all_text_contents())
                if name=='runs':
                    assert page.locator('tbody .table-description').count()==0
                if name=='trace':
                    assert page.locator('.trace-run-control select').evaluate('(e)=>getComputedStyle(e).paddingRight')=='36px'
                if name=='evolution':
                    assert page.locator('.empty-state').first.evaluate('(e)=>getComputedStyle(e).paddingTop')=='16px'
                if name=='placeholders':
                    assert page.locator('input').evaluate('(e)=>getComputedStyle(e,"::placeholder").opacity')=='1'
                page.screenshot(path=str(OUT/f'{name}-390-{theme}-{lang}.png'),full_page=True)
            assert not errors,errors
            context.close()
    browser.close()
(OUT/'results.json').write_text(json.dumps({'screens':20,'console_errors':[],'placeholder':'#526250','contrast_surface':ratios[0],'contrast_page':ratios[1],'runs':len(runs)},indent=2))
print(f'PASS: 20 screenshots; no console errors/overflow; empty badges, duplicate descriptions, select padding and mobile empty state checked. Placeholder contrast: {ratios[0]:.2f}:1 / {ratios[1]:.2f}:1.')
