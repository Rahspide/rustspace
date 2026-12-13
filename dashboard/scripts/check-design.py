"""Phase 1 visual check. Requires Python Playwright, dev :3888 and demo API :17788.
Run: python3 scripts/check-design.py
Artifacts: /tmp/opencode/rustspace-design/shots; no production requests.
"""
import json
from pathlib import Path
from urllib.request import urlopen
from playwright.sync_api import sync_playwright

OUT = Path('/tmp/opencode/rustspace-design/shots')
OUT.mkdir(parents=True, exist_ok=True)
I18N = Path(__file__).resolve().parents[1] / 'src/i18n'
en = json.loads((I18N / 'en.json').read_text())
for language in ['zh', 'ru']:
    translated = json.loads((I18N / f'{language}.json').read_text())
    for group, values in en.items():
        for key in values:
            assert translated.get(group, {}).get(key), f'Missing {language}: {group}.{key}'
items = json.load(urlopen('http://127.0.0.1:17788/api/v1/skills?active_only=false'))['items']
assert len(items) == 38, 'Seed the 38 demo registry records before this check.'
SID = items[0]['skill_id']
results = []
with sync_playwright() as p:
    executable = next((Path.home() / '.cache/ms-playwright').glob('chromium-*/chrome-linux64/chrome'))
    browser = p.chromium.launch(executable_path=str(executable), headless=True, args=['--no-sandbox'])
    for width, height in [(1280, 800), (390, 844)]:
        for theme in ['dark', 'light']:
            for language in ['en', 'ru']:
                context = browser.new_context(viewport={'width': width, 'height': height}, device_scale_factor=1)
                context.add_init_script(f"localStorage.setItem('rustspace-theme','{theme}'); localStorage.setItem('rustspace-lang','{language}');")
                page = context.new_page()
                errors = []
                page.on('pageerror', lambda error: errors.append(str(error)))
                page.on('console', lambda message: errors.append(message.text) if message.type == 'error' else None)
                for name, route in [('overview', '/dashboard'), ('skills', '/skills'), ('detail', '/skills/' + SID)]:
                    page.goto('http://127.0.0.1:3888' + route)
                    page.wait_for_load_state('networkidle')
                    page.locator('h1').wait_for()
                    assert not page.evaluate('document.documentElement.scrollWidth > window.innerWidth'), f'Overflow: {name}/{width}/{theme}/{language}'
                    assert page.locator('html').get_attribute('data-theme') == theme
                    assert page.locator('html').get_attribute('lang') == language
                    page.screenshot(path=str(OUT / f'{name}-{width}-{theme}-{language}.png'), full_page=True)
                    results.append({'screen': name, 'width': width, 'theme': theme, 'language': language, 'errors': list(errors), 'overflow': False})
                assert not errors, errors
                context.close()
    context = browser.new_context(viewport={'width': 390, 'height': 844})
    page = context.new_page()
    page.goto('http://127.0.0.1:3888/skills')
    page.wait_for_load_state('networkidle')
    assert page.locator('html').get_attribute('data-theme') == 'dark'
    assert page.locator('#language').input_value() == 'en'
    with page.expect_response(lambda response: '/api/v1/skills?' in response.url and 'query=accessibility' in response.url):
        page.locator('input[type=search]').fill('accessibility')
    page.wait_for_load_state('networkidle')
    assert page.locator('tbody tr').count() == 1
    page.goto('http://127.0.0.1:3888/skills/' + SID)
    page.wait_for_load_state('networkidle')
    page.locator('.version-list button').first.click()
    page.locator('.version-inspector').wait_for()
    assert 'version=' in page.url
    assert page.locator('.version-inspector pre').inner_text()
    page.screenshot(path=str(OUT / 'version-panel-390-dark-en.png'), full_page=True)
    page.locator('.version-inspector button').filter(has_text='Close').click()
    assert 'version=' not in page.url
    page.locator('.app-footer button').click()
    assert page.locator('dialog').evaluate('(element) => element.open')
    page.keyboard.press('Escape')
    assert not page.locator('dialog').evaluate('(element) => element.open')
    page.locator('#language').select_option('ru')
    page.get_by_role('button', name='Переключить тему').click()
    page.reload()
    page.wait_for_load_state('networkidle')
    assert page.locator('html').get_attribute('data-theme') == 'light'
    assert page.locator('#language').input_value() == 'ru'
    context.close()
    # Old language preference migrates once; no CDN requests are needed.
    context = browser.new_context()
    context.add_init_script("if(!localStorage.getItem('rustspace-lang')) localStorage.setItem('openspace-lang','zh')")
    page = context.new_page()
    page.goto('http://127.0.0.1:3888/dashboard')
    page.wait_for_load_state('networkidle')
    assert page.locator('#language').input_value() == 'zh-CN'
    assert page.evaluate("localStorage.getItem('openspace-lang')") is None
    context.close()
    browser.close()
(OUT / 'results.json').write_text(json.dumps(results, ensure_ascii=False, indent=2))
print('PASS: 24 visual states, no console errors or page overflow; search query, version panel, About, theme/language persistence, language migration, translation key parity.')
