import i18n from 'i18next';
import { initReactI18next } from 'react-i18next';
import en from './en.json';
import zh from './zh.json';
import ru from './ru.json';

function getSavedLanguage(): string {
  try {
    const saved = localStorage.getItem('rustspace-lang') || localStorage.getItem('openspace-lang');
    const language = saved === 'zh' || saved === 'zh-CN' ? 'zh-CN' : saved === 'ru' ? 'ru' : 'en';
    localStorage.setItem('rustspace-lang', language);
    localStorage.removeItem('openspace-lang');
    return language;
  } catch { return 'en'; }
}

i18n.use(initReactI18next).init({
  resources: { en: { translation: en }, 'zh-CN': { translation: zh }, ru: { translation: ru } },
  lng: getSavedLanguage(), fallbackLng: 'en', interpolation: { escapeValue: false },
});
i18n.on('languageChanged', language => {
  document.documentElement.lang = language;
  try { localStorage.setItem('rustspace-lang', language); } catch { /* Storage may be disabled. */ }
});
export default i18n;
