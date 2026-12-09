import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import { emit } from '@tauri-apps/api/event';
const calls: {command: string; args: unknown}[] = [];
let recognition = {languageMode: 'fa', beamWidth: 1, threads: 4, autoThreads: true};
let quick = {enabled: true, shortcut: 'Ctrl+Shift+Space', mode: 'toggle', autoPaste: false, timeoutSeconds: 15, showWaveform: true};
const overlay = new URLSearchParams(location.search).get('window') === 'quick-dictation';
mockWindows(overlay ? 'quick-dictation' : 'main');
mockIPC(async (command, args: any) => {
  calls.push({command, args});
  switch (command) {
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
