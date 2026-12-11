import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import { emit } from '@tauri-apps/api/event';
let fileAttempts = 0;
let rejectAudio: ((error: Error) => void) | undefined;
const calls: {command: string; args: unknown}[] = [];
let recognition = {languageMode: 'fa', beamWidth: 1, threads: 4, autoThreads: true};
let quick = {enabled: true, shortcut: 'Ctrl+Shift+Space', mode: 'toggle', autoPaste: false, timeoutSeconds: 15, showWaveform: true};
let online={enabled:false,hasKey:false,model:'gemini-4-hydrogen'};
const overlay = new URLSearchParams(location.search).get('window') === 'quick-dictation';
mockWindows(overlay ? 'quick-dictation' : 'main');
mockIPC(async (command, args: any) => {
  calls.push({command, args});
  switch (command) {
    case 'transcribe_offline_audio_file':
      if (!(args instanceof ArrayBuffer) || new Uint8Array(args)[0] !== 1) throw new Error('Unexpected audio payload');
      if (++fileAttempts === 1) throw new Error('Temporary model failure');
      if (fileAttempts === 3) return new Promise<string>((_, reject) => { rejectAudio = reject; });
      return 'Recovered transcript.';
    case 'cancel_offline_audio_file':
      rejectAudio?.(new Error('Transcription cancelled.'));
      rejectAudio = undefined;
      return null;
    case 'export_audio_transcript': return true;
    case 'get_audio_file_limits': return { maxMib: 64, maxMinutes: 5 };
    case 'save_audio_file_limits': return args.limits;
    case 'get_online_status': return online;
    case 'configure_online': online={enabled:args.enabled,hasKey:args.enabled && (!!args.apiKey || online.hasKey),model:args.model}; return online;
    case 'check_stable_update': return {version:'1.0.1',notes:'Stable release notes'};
    case 'installed_asr_models': return [];
    case 'check_model_update': return {sha:'a'.repeat(40),size:32000000,available:false};
    case 'edit_text_online': return 'Cloud corrected text.';
    case 'get_recognition_settings': return recognition;
    case 'get_quick_dictation_settings': return quick;
    case 'get_model_status': return {isInstalled: true, isLoaded: true, status: 'loaded'};
    case 'list_input_devices': return [];
    case 'update_recognition_settings': recognition = args.settings; return recognition;
    case 'update_quick_dictation_settings': quick = args.settings; return quick;
    case 'start_quick_dictation_session': await emit('quick-dictation://started', 'current'); return null;
    case 'stop_quick_dictation_session':
      await emit('voiceclip://result', {sessionId: 'current', text: recognition.languageMode === 'en' ? 'Hello world.' : 'سلام دنیا.', pasted: false, error: null});
      return null;
    case 'cancel_quick_dictation_session':
    case 'dismiss_quick_dictation': await emit('quick-dictation://dismissed'); return null;
    case 'ui_ready':
    case 'copy_text': return null;
    default: throw new Error(`Unexpected native command: ${command}`);
  }
}, {shouldMockEvents: true});
(window as any).voiceclipTest = {emit, calls};
await import('../src/main');
