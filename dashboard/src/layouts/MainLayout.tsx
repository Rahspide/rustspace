import { useEffect, useRef, useState } from 'react';
import { NavLink, Outlet } from 'react-router-dom';
import { useTranslation } from 'react-i18next';

export default function MainLayout() {
  const { t, i18n } = useTranslation();
  const about = useRef<HTMLDialogElement>(null);
  const [theme, setTheme] = useState(() => {
    try { return localStorage.getItem('rustspace-theme') === 'light' ? 'light' : 'dark'; }
    catch { return 'dark'; }
  });
  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    try { localStorage.setItem('rustspace-theme', theme); } catch { /* Storage may be disabled. */ }
  }, [theme]);
  useEffect(() => { document.documentElement.lang = i18n.language; }, [i18n.language]);
  return (
    <div className="app-shell">
      <header className="app-header">
        <NavLink to="/dashboard" className="brand" aria-label="RustSpace"><img src="/rustspace.svg" width="26" height="26" alt="" />RustSpace</NavLink>
        <nav className="main-nav" aria-label={t('shell.navigation')}>
          {(['dashboard', 'skills', 'evolution', 'workflows'] as const).map(key => (
            <NavLink key={key} to={`/${key}`} className={({ isActive }) => isActive ? 'is-active' : ''}>{t(`nav.${key}`)}</NavLink>
          ))}
        </nav>
        <div className="shell-controls">
          <label className="sr-only" htmlFor="language">{t('langSwitch.label')}</label>
          <select id="language" value={i18n.language} onChange={event => void i18n.changeLanguage(event.target.value)}>
            <option value="en">English</option><option value="zh-CN">简体中文</option><option value="ru">Русский</option>
          </select>
          <button type="button" className="btn-outline" onClick={() => setTheme(theme === 'dark' ? 'light' : 'dark')} aria-label={t('shell.switchTheme')} aria-pressed={theme === 'light'}>{theme === 'dark' ? '◐' : '◑'} <span>{t(`shell.${theme}`)}</span></button>
          <button type="button" className="btn-outline about-button" onClick={() => about.current?.showModal()}>{t('shell.about')}</button>
        </div>
      </header>
      <main className="app-main"><Outlet /></main>
      <footer className="app-footer"><span className="font-mono">RustSpace / MCP</span><button type="button" onClick={() => about.current?.showModal()}>{t('shell.about')}</button></footer>
      <dialog ref={about} className="modal" aria-labelledby="about-title" onClick={event => { if (event.target === event.currentTarget) about.current?.close(); }}>
        <div className="flex items-center justify-between gap-4 mb-5"><h2 id="about-title">{t('shell.about')}</h2><button type="button" className="btn-outline" onClick={() => about.current?.close()}>{t('common.close')}</button></div>
        <section className="space-y-3"><h3>{t('help.howToWork')}</h3><ol className="list-decimal pl-5 space-y-2">{['find', 'check', 'decide'].map(key => <li key={key}>{t(`help.${key}`)}</li>)}</ol></section>
        <dl className="about-definitions mt-5">{['classes', 'score', 'trust', 'admission', 'signalOnly'].map(key => <div key={key}><dt className="font-semibold">{t(`help.${key}Title`)}</dt><dd className="text-muted">{t(`help.${key}`)}</dd></div>)}</dl>
        <hr className="my-5 border-[color:var(--color-border)]" /><p>{t('shell.aboutText')}</p><p className="text-muted mt-4">{t('shell.credit')}</p>
      </dialog>
    </div>
  );
}
