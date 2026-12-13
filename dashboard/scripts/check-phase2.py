"""Run against dev :3888 and demo API :17788. Populated phase-2 data is intercepted,
not written to the API. No mutation request is allowed. Screens: /tmp/opencode/rustspace-design/shots.
"""
import json
from pathlib import Path
from urllib.request import urlopen
from playwright.sync_api import sync_playwright

OUT = Path('/tmp/opencode/rustspace-design/shots')
OUT.mkdir(parents=True, exist_ok=True)
STAMP = '2026-12-13T05:01:49Z'
SID = json.load(urlopen('http://127.0.0.1:17788/api/v1/skills?active_only=false'))['items'][0]['skill_id']
# Deliberately synthetic visual fixtures. No results are attributed to real runs.
run = dict(id='design-fixture', path='demo/design-fixture', log_folder='demo', log_folder_label='Demo logs', log_relative_path='demo/design-fixture', task_id='demo-accessibility', task_name='Accessibility audit / keyboard navigation', instruction='Check keyboard access, focus visibility and readable status labels. Демонстрационная проверка длинных подписей интерфейса.', status='completed', iterations=2, execution_time=42, start_time=STAMP, end_time=STAMP, success_count=2, success_rate=1, total_steps=2, backend_counts={'local':2}, tool_counts={'inspect':2}, agent_action_count=1, has_video=False, video_url=None, screenshot_count=1, selected_skills=[SID])
events = [dict(event_id=f'demo-{i}', sequence=i, timestamp=STAMP, iteration=1, harness=harness, source='demo fixture', title=title, summary='Synthetic visual fixture. Демонстрационные данные для проверки интерфейса.', based_on=['SKILL.md / accessibility-audit'], decision='Inspect visible keyboard focus before reporting the result.', impact='No production data was changed.', status='success', agent_name='reviewer', tool_name='inspect', backend='local', inputs=[dict(label='Target', kind='json', preview='Local dashboard', value={'target':'http://localhost:3888','mode':'read-only'})], outputs=[dict(label='Result',kind='text',preview='Focus is visible.',value='Focus is visible.')], metadata={'fixture':True}, raw={'fixture':True}) for i,harness,title in [(1,'skill','Selected accessibility skill'),(2,'tool_execution','Inspect focus and keyboard navigation'),(3,'outcome','Audit completed')]]
run.update(metadata={'backends':['local'],'skill_selection':{'method':'query'}}, statistics={'total_steps':2,'success_count':2,'success_rate':1,'backends':{'local':2},'tools':{'inspect':2}}, trajectory=[],plans=[],decisions=[],agent_actions=[],agent_statistics={'total_actions':1,'by_agent':{'reviewer':1},'by_type':{'review':1}}, timeline=[dict(timestamp=STAMP,type='tool_execution',step=i,label='inspect',backend='local',status='success',details={'command':'inspect','result':{'status':'success','exit_code':0,'stdout':'Focus ring visible'}}) for i in [1,2]], trace={'summary':dict(total_events=3,harness_counts={'skill':1,'tool_execution':1,'outcome':1},agents=['reviewer'],tools=['inspect'],iterations=[1],has_conversation_log=False,has_agent_actions=True,has_tool_trajectory=True,source_files={},workflow_id='design-fixture'),'events':events}, artifacts={'init_screenshot_url':None,'screenshots':[{'name':'Keyboard focus / demo','path':'focus.svg','url':'/rustspace.svg'}],'video_url':None})
candidate=dict(candidate_id='demo-candidate',proposed_action='Review keyboard focus guidance / Проверка доступности клавиатурной навигации',status='pending',admission_id='demo-admission',source_task_ids=['demo-accessibility'],target_skill_ids=[SID],decision_id='demo-decision',decision_snapshot={},evidence_refs=['demo-evidence'],similar_skill_ids=[],recurrence='single',recurrence_count=1,merge_key='demo-merge',created_at=STAMP,updated_at=STAMP,blocked_reason='Evidence requires manual review',needed_evidence=['Keyboard navigation recording'])
job=dict(job_id='demo-job',trigger_type='quality_signal',reason='Review keyboard navigation evidence',reason_tags=[],status='completed',scope={},manifest_watermark=1,evidence_profile='demo',subprofile='read-only',idempotency_key='demo-job',created_at=STAMP,packet_ids=[],decision_ids=['demo-decision'],admission_ids=['demo-admission'],candidate_ids=['demo-candidate'],validation_ids=[],action_ids=[])
review=dict(item_id='demo-review',item_type='candidate',status='pending',title='Inspect keyboard navigation evidence',summary='A candidate needs evidence review before admission.',created_at=STAMP,updated_at=STAMP,candidate_id='demo-candidate',decision_id='demo-decision',action_kind='inspect',approval_available=False)
signal=dict(signal_ref='demo-evidence',signal_type='keyboard_access',subject_type='skill',subject_id=SID,tool_key='inspect',skill_id=SID,actionability='inspect',evidence_status='available',merge_key='demo-merge',raw_backref_count=1,job_id='demo-job',job_status='completed',admission_status='pending',admission_hard_failures=[],admission_warnings=['Manual review required'],not_triggerable_reason='Inspect only')
responses={'/api/v1/workflows':{'items':[run]},'/api/v1/workflows/design-fixture':run,'/api/v1/evolution/jobs':{'items':[job]},'/api/v1/evolution/jobs/demo-job':job,'/api/v1/evolution/candidates':{'items':[candidate]},'/api/v1/evolution/candidates/demo-candidate':candidate,'/api/v1/evolution/decisions/demo-decision':{'decision':'inspect','fixture':True},'/api/v1/evolution/review-items':{'items':[review]},'/api/v1/quality-signals':{'items':[signal]},'/api/v1/evidence/refs/demo-evidence/preview':{'ref_id':'demo-evidence','content':'Demo evidence: keyboard focus is visible. No production data.','truncated':False,'max_chars':2000}}
results=[]
with sync_playwright() as p:
    browser=p.chromium.launch(executable_path=str(next((Path.home()/'.cache/ms-playwright').glob('chromium-*/chrome-linux64/chrome'))),args=['--no-sandbox'])
    for width,height in [(1280,800),(390,844)]:
        for theme in ['dark','light']:
            for lang in ['en','ru']:
                context=browser.new_context(viewport={'width':width,'height':height})
                context.add_init_script(f"localStorage.setItem('rustspace-lang','{lang}');localStorage.setItem('rustspace-theme','{theme}')")
                page=context.new_page(); errors=[]; mutations=[]
                page.on('pageerror',lambda error:errors.append(str(error)))
                page.on('console',lambda message: errors.append(message.text) if message.type=='error' else None)
                def route_handler(route):
                    request=route.request
                    if request.method not in ['GET','HEAD']:
                        mutations.append(request.url);route.abort();return
                    path=request.url.split('3888')[-1].split('?')[0]
                    if path in responses:route.fulfill(json=responses[path])
                    else:route.continue_()
                page.route('**/api/**',route_handler)
                screens=[('overview','/dashboard'),('skills','/skills'),('detail','/skills/'+SID),('evolution','/evolution'),('runs','/workflows'),('run-detail','/workflows/design-fixture'),('trace','/workflows/design-fixture/trace')]
                for name,url in screens:
                    page.goto('http://127.0.0.1:3888'+url);page.wait_for_load_state('networkidle');page.locator('h1').wait_for()
                    assert not page.evaluate('document.documentElement.scrollWidth > window.innerWidth'),f'overflow {name}/{width}/{theme}/{lang}'
                    page.screenshot(path=str(OUT/f'phase2-{name}-{width}-{theme}-{lang}.png'),full_page=True)
                    results.append(dict(screen=name,width=width,theme=theme,lang=lang,fixture=name in ['evolution','runs','run-detail','trace'],errors=list(errors)))
                # Inspect a signal and candidate; do not activate Reject or submit confirmation.
                page.goto('http://127.0.0.1:3888/evolution');page.wait_for_load_state('networkidle')
                page.get_by_role('button',name='Inspect signal' if lang=='en' else 'Просмотреть сигнал',exact=True).click()
                assert page.locator('#evolution-inspector').inner_text().find('demo-evidence')>=0
                page.get_by_role('button',name=candidate['proposed_action']).click();page.wait_for_load_state('networkidle')
                page.get_by_role('button',name='demo-evidence',exact=True).click();page.wait_for_load_state('networkidle')
                page.get_by_text('Demo evidence: keyboard focus is visible. No production data.',exact=True).wait_for()
                page.screenshot(path=str(OUT/f'phase2-evidence-{width}-{theme}-{lang}.png'),full_page=True)
                # Display native confirmation without clicking the mutation control.
                page.locator('dialog[aria-labelledby=reject-title]').evaluate('(dialog)=>dialog.showModal()')
                assert page.locator('dialog[aria-labelledby=reject-title] button').count()==2
                page.screenshot(path=str(OUT/f'phase2-confirmation-{width}-{theme}-{lang}.png'))
                page.keyboard.press('Escape')
                page.keyboard.press('Tab')
                assert page.evaluate("getComputedStyle(document.activeElement).outlineStyle !== 'none'")
                page.goto('http://127.0.0.1:3888/workflows/design-fixture');page.wait_for_load_state('networkidle')
                page.locator('.workflow-expand button').first.click();assert page.locator('.workflow-expand button').first.get_attribute('aria-expanded')=='true'
                assert page.locator('.artifact-link').count()==1
                page.goto('http://127.0.0.1:3888/workflows/design-fixture/trace');page.wait_for_load_state('networkidle')
                page.locator('.trace-search').fill('keyboard');assert page.locator('.trace-event-row').count()>0
                page.locator('.trace-event-row').last.click()
                assert not errors,errors
                assert not mutations,mutations
                context.close()
    # Real empty API states, no fixtures.
    context=browser.new_context(viewport={'width':390,'height':844});page=context.new_page()
    for name in ['evolution','workflows']:
        page.goto('http://127.0.0.1:3888/'+name);page.wait_for_load_state('networkidle');page.screenshot(path=str(OUT/f'phase2-real-empty-{name}.png'),full_page=True)
    context.close()
    for name,url in [('evolution','/evolution'),('trace','/workflows/design-fixture/trace')]:
        context=browser.new_context(viewport={'width':390,'height':844});context.add_init_script("localStorage.setItem('rustspace-lang','zh-CN')")
        page=context.new_page()
        def fixture(route):
            path=route.request.url.split('3888')[-1].split('?')[0]
            if path in responses:route.fulfill(json=responses[path])
            else:route.continue_()
        page.route('**/api/**',fixture);page.goto('http://127.0.0.1:3888'+url);page.wait_for_load_state('networkidle')
        assert not page.evaluate('document.documentElement.scrollWidth > window.innerWidth')
        page.screenshot(path=str(OUT/f'phase2-{name}-390-dark-zh.png'),full_page=True);context.close()
    browser.close()
(OUT/'phase2-results.json').write_text(json.dumps(results,indent=2))
print('PASS: 56 screen states, 2 zh screens, real empty states; evidence preview, signal/candidate inspection, timeline expansion, artifact link, trace filter/selection, visible focus. No mutations sent. Reject confirmation displayed through dialog API only.')
