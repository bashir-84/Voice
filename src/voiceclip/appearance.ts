import { useEffect, useState } from 'react';

export const palette = [
  { key: 'ink', value: '#24251f', fa: 'متن و نوار تیره', en: 'Ink and dark bar' },
  { key: 'cream', value: '#e6e5c7', fa: 'زمینهٔ پنل‌ها', en: 'Panel background' },
  { key: 'paper', value: '#fbf9df', fa: 'زمینهٔ ویرایشگر و فیلدها', en: 'Editor and field background' },
  { key: 'orange', value: '#ef6a2d', fa: 'رنگ تأکید', en: 'Accent' },
] as const;

type Theme = Partial<Record<typeof palette[number]['key'], string>>;
const key = 'voiceclip.appearance.v1';

function readTheme(): Theme {
  const values: Theme = {};
  try {
    const saved = JSON.parse(localStorage.getItem(key) || '{}');
    for (const color of palette) {
      if (/^#[0-9a-f]{6}$/i.test(saved?.[color.key])) values[color.key] = saved[color.key];
    }
  } catch { /* use the default palette */ }
  return values;
}

export function useVoiceClipTheme() {
  const [values, setValues] = useState(readTheme);
  useEffect(() => {
    const sync = (event: StorageEvent) => {
      if (event.key === key || event.key === null) setValues(readTheme());
    };
    window.addEventListener('storage', sync);
    return () => window.removeEventListener('storage', sync);
  }, []);
  useEffect(() => {
    for (const color of palette) document.documentElement.style.setProperty('--' + color.key, values[color.key] ?? color.value);
  }, [values]);
  return { values, save(next: Theme) {
    localStorage.setItem(key, JSON.stringify(next));
    setValues(next);
  } };
}
