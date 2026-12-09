import React from 'react';
import {
  Home,
  FileAudio,
  History,
  Sparkles,
  Cpu,
  Menu,
  X,
  BookA,
  AlignLeft,
  ArrowUpDown,
  Info,
  Globe,
} from 'lucide-react';
import { DashboardTab } from '../dashboard/Sidebar';
import { useLanguage } from '../../i18n/LanguageContext';

interface MobileBottomNavProps {
  activeTab: DashboardTab;
  setActiveTab: (tab: DashboardTab) => void;
  onOpenDrawer: () => void;
}

export const MobileBottomNav: React.FC<MobileBottomNavProps> = ({
  activeTab,
  setActiveTab,
  onOpenDrawer,
}) => {
  const { language } = useLanguage();

  const items: Array<{ id: DashboardTab; labelFa: string; labelEn: string; icon: React.ReactNode }> = [
    { id: 'home', labelFa: 'خانه', labelEn: 'Home', icon: <Home className="w-4 h-4" /> },
    {
      id: 'file_transcribe',
      labelFa: 'فایل',
      labelEn: 'Files',
      icon: <FileAudio className="w-4 h-4" />,
    },
    {
      id: 'full_history',
      labelFa: 'تاریخچه',
      labelEn: 'History',
      icon: <History className="w-4 h-4" />,
    },
    { id: 'llm', labelFa: 'جمنای', labelEn: 'Gemini', icon: <Sparkles className="w-4 h-4" /> },
    { id: 'system', labelFa: 'مدل‌ها', labelEn: 'Models', icon: <Cpu className="w-4 h-4" /> },
  ];

  return (
    <nav className="md:hidden shrink-0 bg-[#0e0f13]/95 backdrop-blur-xl border-t border-white/[0.08] px-1.5 py-1.5 flex items-center justify-around">
      {items.map((item) => {
        const active = activeTab === item.id;
        return (
          <button
            key={item.id}
            onClick={() => setActiveTab(item.id)}
            className={`flex flex-col items-center justify-center gap-0.5 px-2.5 py-1 rounded-xl text-[10px] font-medium transition-colors ${
              active ? 'text-cyan-300 bg-cyan-500/15' : 'text-slate-400 hover:text-slate-200'
            }`}
          >
            {item.icon}
            <span>{language === 'fa' ? item.labelFa : item.labelEn}</span>
          </button>
        );
      })}

      <button
        onClick={onOpenDrawer}
        className="flex flex-col items-center justify-center gap-0.5 px-2.5 py-1 rounded-xl text-[10px] font-medium text-slate-400 hover:text-slate-200"
      >
        <Menu className="w-4 h-4" />
        <span>{language === 'fa' ? 'بیشتر' : 'More'}</span>
      </button>
    </nav>
  );
};

interface MobileDrawerProps {
  isOpen: boolean;
  onClose: () => void;
  activeTab: DashboardTab;
  setActiveTab: (tab: DashboardTab) => void;
}

export const MobileDrawer: React.FC<MobileDrawerProps> = ({
  isOpen,
  onClose,
  activeTab,
  setActiveTab,
}) => {
  const { language, setLanguage, t } = useLanguage();

  if (!isOpen) return null;

  const extraItems: Array<{ id: DashboardTab; label: string; icon: React.ReactNode }> = [
    { id: 'dictionary', label: t('tabDictionary'), icon: <BookA className="w-4 h-4" /> },
    { id: 'rules', label: t('tabFormattingRules'), icon: <AlignLeft className="w-4 h-4" /> },
    { id: 'import_export', label: t('tabImportExport'), icon: <ArrowUpDown className="w-4 h-4" /> },
    { id: 'about', label: t('tabAbout'), icon: <Info className="w-4 h-4" /> },
  ];

  const handleSelect = (id: DashboardTab) => {
    setActiveTab(id);
    onClose();
  };

  return (
    <div
      className="fixed inset-0 z-50 bg-black/70 backdrop-blur-sm md:hidden flex justify-end"
      onClick={onClose}
    >
      <div
        className="w-72 max-w-[82vw] h-full bg-[#141518] border-s border-white/10 p-4 flex flex-col justify-between shadow-2xl"
        onClick={(e) => e.stopPropagation()}
        dir={language === 'fa' ? 'rtl' : 'ltr'}
      >
        <div className="space-y-4">
          <div className="flex items-center justify-between pb-3 border-b border-white/[0.08]">
            <span className="text-sm font-bold text-slate-100">VoxaLocal</span>
            <button
              onClick={onClose}
              className="p-1.5 rounded-lg text-slate-400 hover:text-white hover:bg-white/[0.08]"
            >
              <X className="w-4 h-4" />
            </button>
          </div>

          <div className="space-y-1">
            {extraItems.map((item) => (
              <button
                key={item.id}
                onClick={() => handleSelect(item.id)}
                className={`w-full flex items-center gap-3 px-3 py-2.5 rounded-xl text-xs font-medium transition-colors ${
                  activeTab === item.id
                    ? 'bg-cyan-500/15 text-cyan-300 border border-cyan-500/30'
                    : 'text-slate-300 hover:bg-white/[0.05]'
                }`}
              >
                {item.icon}
                <span>{item.label}</span>
              </button>
            ))}
          </div>
        </div>

        <button
          onClick={() => setLanguage(language === 'fa' ? 'en' : 'fa')}
          className="w-full flex items-center justify-between px-3 py-2.5 rounded-xl bg-white/[0.05] border border-white/[0.08] text-xs text-slate-200"
        >
          <span className="flex items-center gap-2">
            <Globe className="w-4 h-4 text-cyan-400" />
            <span>{language === 'fa' ? 'زبان رابط کاربری' : 'UI Language'}</span>
          </span>
          <span className="font-mono text-cyan-300">{language === 'fa' ? 'FA → EN' : 'EN → FA'}</span>
        </button>
      </div>
    </div>
  );
};

