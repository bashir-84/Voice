import React, { createContext, useContext, useEffect, useState } from 'react';
import { emit, listen } from '@tauri-apps/api/event';

export type AppTheme = 'dark' | 'light';

const STORAGE_KEY = 'voxalocal_theme';

interface ThemeContextValue {
  theme: AppTheme;
  setTheme: (theme: AppTheme) => void;
  toggleTheme: () => void;
}

const ThemeContext = createContext<ThemeContextValue>({
  theme: 'dark',
  setTheme: () => {},
  toggleTheme: () => {},
});

function applyThemeToDom(theme: AppTheme) {
  const root = document.documentElement;
  if (theme === 'light') {
    root.classList.add('theme-light');
    root.style.colorScheme = 'light';
  } else {
    root.classList.remove('theme-light');
    root.style.colorScheme = 'dark';
  }
}

export const ThemeProvider: React.FC<{ children: React.ReactNode }> = ({ children }) => {
  const [theme, setThemeState] = useState<AppTheme>(() => {
    try {
      const saved = localStorage.getItem(STORAGE_KEY);
      return saved === 'light' ? 'light' : 'dark';
    } catch {
      return 'dark';
    }
  });

  useEffect(() => {
    applyThemeToDom(theme);
  }, [theme]);

  useEffect(() => {
    const onStorage = (e: StorageEvent) => {
      if (e.key === STORAGE_KEY && (e.newValue === 'light' || e.newValue === 'dark')) {
        setThemeState(e.newValue);
      }
    };
    window.addEventListener('storage', onStorage);

    let unlisten: (() => void) | undefined;
    listen<AppTheme>('theme://changed', (event) => {
      if (event.payload === 'light' || event.payload === 'dark') {
        setThemeState(event.payload);
      }
    })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});

    return () => {
      window.removeEventListener('storage', onStorage);
      if (unlisten) unlisten();
    };
  }, []);

  const setTheme = (next: AppTheme) => {
    setThemeState(next);
    try {
      localStorage.setItem(STORAGE_KEY, next);
    } catch {
      // Ignore storage failures
    }
    emit('theme://changed', next).catch(() => {});
  };

  const toggleTheme = () => {
    setTheme(theme === 'dark' ? 'light' : 'dark');
  };

  return (
    <ThemeContext.Provider value={{ theme, setTheme, toggleTheme }}>
      {children}
    </ThemeContext.Provider>
  );
};

export const useTheme = () => useContext(ThemeContext);

