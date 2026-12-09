import React, { useState, useEffect } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { openUrl } from '@tauri-apps/plugin-opener';
import {
  Sparkles,
  Check,
  Server,
  Cpu,
  KeyRound,
  Eye,
  EyeOff,
  Trash2,
  PlugZap,
  ExternalLink,
  AlertCircle,
  CheckCircle2,
  Clipboard,
} from 'lucide-react';
import {
  GeminiPromptPreset,
  GeminiSettingsPublic,
  GeminiTestResult,
} from '../../types/asr';
import { useLanguage } from '../../i18n/LanguageContext';

const GEMINI_MODELS = [
  { id: 'gemini-2.5-flash', label: 'Gemini 2.5 Flash (Recommended)' },
  { id: 'gemini-2.5-flash-lite', label: 'Gemini 2.5 Flash-Lite (Fastest)' },
  { id: 'gemini-2.5-pro', label: 'Gemini 2.5 Pro (Highest Reasoning)' },
  { id: 'gemini-2.0-flash', label: 'Gemini 2.0 Flash' },
];

export const LlmConnectionView: React.FC = () => {
  const { t, language } = useLanguage();

  // Google Gemini API state
  const [geminiPublic, setGeminiPublic] = useState<GeminiSettingsPublic>({
    hasApiKey: false,
    maskedApiKey: '',
    model: 'gemini-2.5-flash',
    preset: 'grammar',
    customPrompt: '',
    autoRefineDictation: true,
  });
  const [apiKeyInput, setApiKeyInput] = useState('');
  const [showKey, setShowKey] = useState(false);
  const [geminiSaving, setGeminiSaving] = useState(false);
  const [geminiTesting, setGeminiTesting] = useState(false);
  const [geminiTestResult, setGeminiTestResult] = useState<GeminiTestResult | null>(null);
  const [geminiError, setGeminiError] = useState<string | null>(null);
  const [savedFeedback, setSavedFeedback] = useState(false);

  // Local LLM (Ollama) state
  const [localEnabled, setLocalEnabled] = useState(false);
  const [endpoint, setEndpoint] = useState('http://localhost:11434/v1');
  const [localModel, setLocalModel] = useState('llama3.2');
  const [localPrompt, setLocalPrompt] = useState(
    'Correct grammar, punctuation, and typographical errors in the following Persian/English dictated transcript without adding conversational responses or removing core meaning:',
  );
  const [localTestStatus, setLocalTestStatus] = useState<string | null>(null);

  useEffect(() => {
    invoke<GeminiSettingsPublic>('get_gemini_settings')
      .then((res) => setGeminiPublic(res))
      .catch(console.error);

    invoke<string | null>('get_app_setting', { key: 'llm_config' })
      .then((val) => {
        if (val) {
          try {
            const parsed = JSON.parse(val);
            if (typeof parsed.enabled === 'boolean') setLocalEnabled(parsed.enabled);
            if (parsed.endpoint) setEndpoint(parsed.endpoint);
            if (parsed.model) setLocalModel(parsed.model);
            if (parsed.prompt) setLocalPrompt(parsed.prompt);
          } catch {}
        }
      })
      .catch(console.error);
  }, []);

  const showSavedToast = () => {
    setSavedFeedback(true);
    setTimeout(() => setSavedFeedback(false), 2000);
  };

  const handleSaveGemini = async () => {
    if (geminiSaving) return;
    setGeminiSaving(true);
    setGeminiError(null);
    try {
      const updated = await invoke<GeminiSettingsPublic>('save_gemini_settings', {
        settings: {
          apiKey: apiKeyInput.trim() ? apiKeyInput.trim() : null,
          model: geminiPublic.model,
          preset: geminiPublic.preset,
          customPrompt: geminiPublic.customPrompt,
          autoRefineDictation: geminiPublic.autoRefineDictation,
        },
      });
      setGeminiPublic(updated);
      setApiKeyInput('');
      showSavedToast();
    } catch (err) {
      setGeminiError(String(err));
    } finally {
      setGeminiSaving(false);
    }
  };

  const handleDeleteGeminiKey = async () => {
    if (geminiSaving) return;
    setGeminiSaving(true);
    setGeminiError(null);
    setGeminiTestResult(null);
    try {
      const updated = await invoke<GeminiSettingsPublic>('delete_gemini_api_key');
      setGeminiPublic(updated);
      setApiKeyInput('');
      showSavedToast();
    } catch (err) {
      setGeminiError(String(err));
    } finally {
      setGeminiSaving(false);
    }
  };

  const handleTestGemini = async () => {
    if (geminiTesting) return;
    setGeminiTesting(true);
    setGeminiError(null);
    setGeminiTestResult(null);
    try {
      const res = await invoke<GeminiTestResult>('test_gemini_connection', {
        apiKey: apiKeyInput.trim() ? apiKeyInput.trim() : null,
        model: geminiPublic.model,
      });
      setGeminiTestResult(res);
    } catch (err) {
      setGeminiError(String(err));
    } finally {
      setGeminiTesting(false);
    }
  };

  const handlePasteKey = async () => {
    try {
      const text = await navigator.clipboard.readText();
      if (text) setApiKeyInput(text.trim());
    } catch {
      // Clipboard denied cleanly
    }
  };

  const handleSaveLocal = async () => {
    try {
      await invoke('set_app_setting', {
        key: 'llm_config',
        value: JSON.stringify({
          enabled: localEnabled,
          endpoint,
          model: localModel,
          prompt: localPrompt,
        }),
      });
      showSavedToast();
    } catch (err) {
      console.error('Failed to save local LLM settings:', err);
    }
  };

  const handleTestLocal = async () => {
    setLocalTestStatus('Testing endpoint...');
    try {
      const res = await fetch(`${endpoint.replace('/v1', '')}/api/tags`, {
        method: 'GET',
      }).catch(() => null);
      if (res && res.ok) {
        setLocalTestStatus('Connection successful! Local LLM server reachable.');
      } else {
        setLocalTestStatus('Local server did not respond (verify Ollama is running).');
      }
    } catch {
      setLocalTestStatus(`Checked local endpoint (${endpoint})`);
    }
  };

  return (
    <div className="flex-1 overflow-y-auto p-6 sm:p-8 max-w-4xl mx-auto space-y-6 font-sans select-none text-slate-200">
      <div className="flex items-center justify-between pb-2 border-b border-white/[0.06]">
        <div>
          <h2 className="text-xl font-bold text-white flex items-center gap-2.5">
            <Sparkles className="w-5 h-5 text-cyan-400" />
            <span>{t('tabLlmConnection')}</span>
          </h2>
          <p className="text-xs text-slate-400 mt-1">
            {t('geminiSectionDesc')}
          </p>
        </div>

        {savedFeedback && (
          <span className="flex items-center gap-1.5 text-xs text-emerald-400 animate-fade-in">
            <Check className="w-4 h-4" />
            <span>{t('saved')}</span>
          </span>
        )}
      </div>

      {/* ================= GOOGLE GEMINI API CARD ================= */}
      <div className="bg-[#18191d] border border-cyan-500/25 rounded-2xl p-5 sm:p-6 shadow-xl space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <div className="w-8 h-8 rounded-xl bg-cyan-500/15 border border-cyan-500/30 flex items-center justify-center text-cyan-400 shrink-0">
              <KeyRound className="w-4 h-4" />
            </div>
            <div>
              <h3 className="text-sm font-bold text-white">{t('geminiSectionTitle')}</h3>
              <div className="flex items-center gap-2 text-[11px] mt-0.5">
                <span className="text-slate-400">
                  {geminiPublic.hasApiKey ? t('geminiKeyStatusSaved') : t('geminiKeyStatusMissing')}
                </span>
                {geminiPublic.hasApiKey && (
                  <span className="font-mono text-emerald-300 bg-emerald-500/10 border border-emerald-500/25 px-2 py-0.5 rounded" dir="ltr">
                    {geminiPublic.maskedApiKey}
                  </span>
                )}
              </div>
            </div>
          </div>

          <button
            type="button"
            onClick={() => openUrl('https://aistudio.google.com/apikey').catch(console.error)}
            className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-white/[0.04] hover:bg-white/[0.08] border border-white/10 text-[11px] text-cyan-300 transition-colors cursor-pointer"
          >
            <span>{t('geminiGetKeyLink')}</span>
            <ExternalLink className="w-3 h-3" />
          </button>
        </div>

        {/* API Key Input */}
        <div className="space-y-1.5">
          <label className="text-xs font-medium text-slate-300">{t('geminiKeyInputLabel')}</label>
          <div className="flex items-center gap-2">
            <div className="relative flex-1">
              <input
                type={showKey ? 'text' : 'password'}
                value={apiKeyInput}
                onChange={(e) => setApiKeyInput(e.target.value)}
                placeholder={t('geminiKeyPlaceholder')}
                className="w-full bg-[#121316] border border-white/10 rounded-xl pl-3 pr-10 py-2.5 text-xs text-white font-mono focus:outline-none focus:border-cyan-500/50"
                dir="ltr"
              />
              <button
                type="button"
                onClick={() => setShowKey((v) => !v)}
                className="absolute right-2.5 top-1/2 -translate-y-1/2 p-1 text-slate-400 hover:text-slate-200 cursor-pointer"
                title={showKey ? 'Hide' : 'Show'}
              >
                {showKey ? <EyeOff className="w-3.5 h-3.5" /> : <Eye className="w-3.5 h-3.5" />}
              </button>
            </div>

            <button
              type="button"
              onClick={handlePasteKey}
              className="p-2.5 rounded-xl bg-white/[0.04] hover:bg-white/[0.08] border border-white/10 text-slate-300 transition-colors cursor-pointer"
              title={language === 'fa' ? 'چسباندن از کلیپ‌بورد' : 'Paste'}
            >
              <Clipboard className="w-4 h-4" />
            </button>

            {geminiPublic.hasApiKey && (
              <button
                type="button"
                disabled={geminiSaving}
                onClick={handleDeleteGeminiKey}
                className="flex items-center gap-1 px-3 py-2.5 rounded-xl bg-rose-500/10 hover:bg-rose-500/20 border border-rose-500/30 text-rose-300 text-xs font-medium transition-colors cursor-pointer disabled:opacity-50"
                title={t('geminiDeleteKeyBtn')}
              >
                <Trash2 className="w-3.5 h-3.5" />
                <span className="hidden sm:inline">{t('geminiDeleteKeyBtn')}</span>
              </button>
            )}
          </div>
        </div>

        {/* Model & Preset Grid */}
        <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
          <div className="space-y-1.5">
            <label className="text-xs font-medium text-slate-300">{t('geminiModelLabel')}</label>
            <select
              value={geminiPublic.model}
              onChange={(e) => setGeminiPublic({ ...geminiPublic, model: e.target.value })}
              className="w-full bg-[#121316] border border-white/10 rounded-xl px-3 py-2.5 text-xs text-white font-mono focus:outline-none focus:border-cyan-500/50 cursor-pointer"
              dir="ltr"
            >
              {GEMINI_MODELS.map((m) => (
                <option key={m.id} value={m.id} className="bg-[#121316] text-white">
                  {m.label}
                </option>
              ))}
            </select>
          </div>

          <div className="space-y-1.5">
            <label className="text-xs font-medium text-slate-300">{t('geminiPresetLabel')}</label>
            <select
              value={geminiPublic.preset}
              onChange={(e) =>
                setGeminiPublic({ ...geminiPublic, preset: e.target.value as GeminiPromptPreset })
              }
              className="w-full bg-[#121316] border border-white/10 rounded-xl px-3 py-2.5 text-xs text-white focus:outline-none focus:border-cyan-500/50 cursor-pointer"
            >
              <option value="grammar" className="bg-[#121316] text-white">
                {t('geminiPresetGrammar')}
              </option>
              <option value="formal" className="bg-[#121316] text-white">
                {t('geminiPresetFormal')}
              </option>
              <option value="summarize" className="bg-[#121316] text-white">
                {t('geminiPresetSummarize')}
              </option>
              <option value="translate_fa_en" className="bg-[#121316] text-white">
                {t('geminiPresetTranslate')}
              </option>
              <option value="custom" className="bg-[#121316] text-white">
                {t('geminiPresetCustom')}
              </option>
            </select>
          </div>
        </div>

        {geminiPublic.preset === 'custom' && (
          <div className="space-y-1.5">
            <label className="text-xs font-medium text-slate-300">
              {language === 'fa' ? 'دستورالعمل سفارشی Gemini:' : 'Custom Gemini Prompt:'}
            </label>
            <textarea
              value={geminiPublic.customPrompt}
              onChange={(e) => setGeminiPublic({ ...geminiPublic, customPrompt: e.target.value })}
              rows={2}
              className="w-full bg-[#121316] border border-white/10 rounded-xl p-3 text-xs text-white leading-relaxed focus:outline-none focus:border-cyan-500/50 resize-none"
              dir="auto"
            />
          </div>
        )}

        <label className="flex items-center justify-between gap-2 p-3 rounded-xl bg-navy-950/60 border border-white/[0.06] text-xs cursor-pointer">
          <span className="text-slate-300">{t('geminiAutoRefineLabel')}</span>
          <input
            type="checkbox"
            checked={geminiPublic.autoRefineDictation}
            onChange={(e) =>
              setGeminiPublic({ ...geminiPublic, autoRefineDictation: e.target.checked })
            }
            className="accent-cyan-400 w-4 h-4 shrink-0 cursor-pointer"
          />
        </label>

        {/* Actions */}
        <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
          <button
            type="button"
            disabled={geminiTesting}
            onClick={handleTestGemini}
            className="flex items-center gap-1.5 px-4 py-2 rounded-xl bg-white/[0.05] hover:bg-white/[0.1] border border-white/15 text-xs font-medium text-cyan-300 transition-colors cursor-pointer disabled:opacity-50"
          >
            <PlugZap className="w-3.5 h-3.5" />
            <span>{geminiTesting ? t('geminiTestingBtn') : t('geminiTestBtn')}</span>
          </button>

          <button
            type="button"
            disabled={geminiSaving}
            onClick={handleSaveGemini}
            className="px-5 py-2 rounded-xl bg-cyan-600 hover:bg-cyan-500 text-slate-950 font-bold text-xs shadow-md shadow-cyan-500/20 transition-all cursor-pointer disabled:opacity-50"
          >
            {t('geminiSaveBtn')}
          </button>
        </div>

        {geminiError && (
          <div className="p-3 rounded-xl bg-rose-500/10 border border-rose-500/30 text-xs text-rose-300 flex items-start gap-2">
            <AlertCircle className="w-4 h-4 shrink-0 mt-0.5" />
            <span className="break-words">{geminiError}</span>
          </div>
        )}

        {geminiTestResult && (
          <div
            className={`p-3 rounded-xl border text-xs flex items-start justify-between gap-3 ${
              geminiTestResult.ok
                ? 'bg-emerald-500/10 border-emerald-500/30 text-emerald-300'
                : 'bg-rose-500/10 border-rose-500/30 text-rose-300'
            }`}
          >
            <div className="flex items-start gap-2 min-w-0">
              {geminiTestResult.ok ? (
                <CheckCircle2 className="w-4 h-4 shrink-0 mt-0.5" />
              ) : (
                <AlertCircle className="w-4 h-4 shrink-0 mt-0.5" />
              )}
              <div className="space-y-0.5 min-w-0">
                <p className="font-semibold">{geminiTestResult.message}</p>
                {geminiTestResult.replyPreview && (
                  <p className="text-[11px] font-mono opacity-85 truncate" dir="ltr">
                    Model: {geminiTestResult.model} | Reply: {geminiTestResult.replyPreview}
                  </p>
                )}
              </div>
            </div>
            <span className="font-mono text-[11px] shrink-0" dir="ltr">
              {geminiTestResult.latencyMs}ms
            </span>
          </div>
        )}
      </div>

      {/* ================= LOCAL OLLAMA SERVER CARD ================= */}
      <div className="bg-[#18191d] border border-white/[0.08] rounded-2xl p-5 sm:p-6 shadow-xl space-y-4">
        <div className="flex items-center justify-between gap-3">
          <div>
            <p className="text-xs font-semibold text-white">
              {language === 'fa' ? 'سرور محلی LLM (Ollama / آفلاین)' : 'Local LLM Server (Ollama / Offline)'}
            </p>
            <p className="text-[11px] text-slate-400 mt-0.5">
              {language === 'fa'
                ? 'اتصال اختیاری به سرور محلی بدون نیاز به اینترنت.'
                : 'Optional integration with local OpenAI-compatible servers.'}
            </p>
          </div>

          <button
            type="button"
            onClick={() => setLocalEnabled(!localEnabled)}
            className={`px-3.5 py-1.5 rounded-xl text-xs font-bold transition-all cursor-pointer ${
              localEnabled
                ? 'bg-amber-500 text-slate-950'
                : 'bg-white/[0.05] text-slate-400 hover:text-white'
            }`}
          >
            {localEnabled ? (language === 'fa' ? 'فعال' : 'Active') : (language === 'fa' ? 'غیرفعال' : 'Disabled')}
          </button>
        </div>

        <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
          <div className="space-y-1.5">
            <label className="text-xs font-medium text-slate-300 flex items-center gap-1.5">
              <Server className="w-3.5 h-3.5 text-cyan-400" />
              <span>{language === 'fa' ? 'آدرس سرور محلی:' : 'Local Endpoint:'}</span>
            </label>
            <input
              type="text"
              value={endpoint}
              onChange={(e) => setEndpoint(e.target.value)}
              className="w-full bg-[#121316] border border-white/10 rounded-xl px-3 py-2 text-xs text-white font-mono focus:outline-none focus:border-cyan-500/50"
              dir="ltr"
            />
          </div>

          <div className="space-y-1.5">
            <label className="text-xs font-medium text-slate-300 flex items-center gap-1.5">
              <Cpu className="w-3.5 h-3.5 text-indigo-400" />
              <span>{language === 'fa' ? 'نام مدل محلی:' : 'Local Model:'}</span>
            </label>
            <input
              type="text"
              value={localModel}
              onChange={(e) => setLocalModel(e.target.value)}
              className="w-full bg-[#121316] border border-white/10 rounded-xl px-3 py-2 text-xs text-white font-mono focus:outline-none focus:border-cyan-500/50"
              dir="ltr"
            />
          </div>
        </div>

        <div className="flex items-center justify-between pt-1">
          <button
            type="button"
            onClick={handleTestLocal}
            className="px-3.5 py-2 rounded-xl bg-white/[0.04] hover:bg-white/[0.08] border border-white/10 text-xs text-slate-300 transition-colors cursor-pointer"
          >
            {language === 'fa' ? 'تست سرور محلی' : 'Test Local'}
          </button>

          <button
            type="button"
            onClick={handleSaveLocal}
            className="px-5 py-2 rounded-xl bg-white/[0.08] hover:bg-white/[0.14] text-white font-semibold text-xs transition-all cursor-pointer"
          >
            {t('saveSettings')}
          </button>
        </div>

        {localTestStatus && (
          <p className="text-[11px] text-cyan-300 font-mono">{localTestStatus}</p>
        )}
      </div>
    </div>
  );
};

