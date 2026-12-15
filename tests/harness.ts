import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import { emit } from '@tauri-apps/api/event';
const drafts = JSON.parse(sessionStorage.getItem('testDrafts') || '{}');
const capsule = {wave:1, time:1, caption:1, language:1, locked:0, scale:100, opacity:100};
let stagedSize = 0;
let historyLimit = 100;
let recordings = [{id:'recording-1',title:'complete',text:'آزمون تاریخچه',createdAt:'2026-01-01T10:00:00Z',durationSecs:1,trash:false,starred:false,language:'fa',hasAudio:true,sizeBytes:32000}];
let meetings = [{id:'meeting-1',title:'جلسهٔ آزمایشی'}];
let fileAttempts = 0;
let rejectAudio: ((error: Error) => void) | undefined;
const calls: {command: string; args: unknown}[] = [];
let recognition = {languageMode: 'fa', beamWidth: 1, threads: 4, autoThreads: true};
let quick = {enabled: true, shortcut: 'Ctrl+Shift+Space', mode: 'toggle', autoPaste: false, timeoutSeconds: 15, showWaveform: true};
const overlay = new URLSearchParams(location.search).get('window') === 'quick-dictation';
mockWindows(overlay ? 'quick-dictation' : 'main');
mockIPC(async (command, args: any) => {
  calls.push({command, args});
  switch (command) {
    case 'capsule_preferences': return {...capsule};
    case 'set_capsule_preference': Object.assign(capsule, {[args.key]: args.value}); return null;
    case 'get_voice_actions': return {enabled:true, actions:[{id:'delete',enabled:true,fa:'جمله قبلی پاک شود',en:'delete last sentence'}]};
    case 'get_personal_dictionary': return {enabled:true,files:false,meetings:true,entries:[{id:'sample',enabled:true,aliases:['ویس کلیپ','voice clip'],replacement:'VoiceClip',scope:'both'}]};
    case 'repair_interrupted_meetings':
    case 'switch_dictation_language':
    case 'enable_audio_transcript_quit_flush':
    case 'discard_staged_wave':
    case 'append_staged_wave': return null;
    case 'begin_staged_wave': stagedSize = args.size; return null;
    case 'audio_transcript_migration_done': return true;
    case 'list_audio_transcripts': return Object.values(drafts);
    case 'get_audio_transcript': return drafts[args.id];
    case 'save_audio_transcript': {
      const row = args.row;
      const revision = (drafts[row.id]?.revision ?? 0) + 1;
      drafts[row.id] = {...row, revision};
      sessionStorage.setItem('testDrafts', JSON.stringify(drafts));
      return revision;
    }
    case 'manage_recordings':
      for (const row of recordings) if (args.ids.includes(row.id)) row.trash = args.action === 'trash';
      return null;
    case 'transcribe_staged_wave':
      if (stagedSize < 44) throw new Error('Could not decode audio');
      if (args.format !== 'wav') throw new Error('Unexpected format');
      return convert();
    case 'transcribe_offline_audio_file':
      if (!(args instanceof ArrayBuffer) || new Uint8Array(args)[0] !== 1) throw new Error('Unexpected audio payload');
      return convert();
    case 'cancel_offline_audio_file':
      rejectAudio?.(new Error('Transcription cancelled.'));
      rejectAudio = undefined;
      return null;
    case 'export_audio_transcript': return true;
    case 'get_audio_source': return 'microphone';
    case 'get_history_limit': return historyLimit;
    case 'set_history_limit': historyLimit = args.limit; return null;
    case 'recent_recordings': return recordings;
    case 'delete_recordings': recordings = recordings.filter(row => !args.ids.includes(row.id)); return null;
    case 'list_meetings': return meetings;
    case 'delete_meetings': meetings = meetings.filter(row => !args.ids.includes(row.id)); return null;
    case 'set_shortcut_capture':
    case 'open_recordings_folder':
    case 'open_meetings_folder': return null;
    case 'get_audio_file_limits': return { maxMib: 64, maxMinutes: 5 };
    case 'save_audio_file_limits': return args.limits;
    case 'check_stable_update': return {version:'1.0.1',notes:'Stable release notes'};
    case 'installed_asr_models': return [];
    case 'get_recognition_settings': return recognition;
    case 'get_quick_dictation_settings': return quick;
    case 'get_model_status': return {isInstalled: true, isLoaded: true, status: 'loaded'};
    case 'list_input_devices': return [];
    case 'update_recognition_settings': recognition = args.settings; return recognition;
    case 'update_quick_dictation_settings':
      if (args.settings.shortcut === 'Ctrl+A') throw new Error('This shortcut is reserved or commonly used.');
      quick = args.settings; return quick;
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

function convert() {
      if (++fileAttempts === 1) throw new Error('Temporary model failure');
      if (fileAttempts === 3) return new Promise<string>((_, reject) => { rejectAudio = reject; });
      return 'Recovered transcript.';
}
