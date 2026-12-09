import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import { useLanguage } from '../i18n/LanguageContext';

type Status = {enabled: boolean; hasKey: boolean; model: string};
type ModelUpdate = {sha: string; size: number; available: boolean};
export function OnlinePanel({text, recording, speechLanguage, onApply}: {text: string; recording: boolean; speechLanguage: string; onApply: (value: string) => void}) {
  const {t} = useLanguage();
  const [status,setStatus]=useState<Status>({enabled:false,hasKey:false,model:'gemini-4-hydrogen'});
  const [key,setKey]=useState('');
  const [model,setModel]=useState('gemini-4-hydrogen');
  const [busy,setBusy]=useState(false);
  const [error,setError]=useState('');
  const [notice,setNotice]=useState('');
  const [preview,setPreview]=useState('');
  const [previous,setPrevious]=useState<string|null>(null);
  const [update,setUpdate]=useState<ModelUpdate|null>(null);
  const [releaseUrl,setReleaseUrl]=useState<string|null>(null);
  useEffect(()=>{let active=true; invoke<Status>('get_online_status').then(value=>{if(active){setStatus(value);setModel(value.model);}}).catch(e=>{if(active)setError(String(e));}); return()=>{active=false;};},[]);
  async function run(task:()=>Promise<unknown>) {setBusy(true);setError('');setNotice('');try{await task();}catch(e){setError(String(e));}finally{setBusy(false);}}
  async function configure(enabled:boolean) {
    await run(async()=>{
      const value=await invoke<Status>('configure_online',{enabled,apiKey:key.trim()||null,model});
      setStatus(value);setKey('');setNotice(t('vcOnlineSaved'));
    });
  }
  async function upload() {
    const path=await open({title:t('vcUploadAudio'),multiple:false,filters:[{name:'Audio',extensions:['wav','mp3','m4a','ogg','flac']}]});
    if(typeof path==='string') setPreview(await invoke<string>('transcribe_file_online',{path,language:speechLanguage}));
  }
  return <details className="online-panel"><summary>{t('vcOnlineTitle')}</summary>
    <div className="settings">
      <p className="hint">{t('vcOnlineHint')}</p>
      <label className="check"><input type="checkbox" checked={status.enabled} disabled={busy} onChange={event=>void configure(event.target.checked)}/>{t('vcOnlineEnable')}</label>
      {status.enabled && <>
        <div className="actions">
          <button disabled={busy} onClick={()=>void run(async()=>{const result=await invoke<{version:string;available:boolean;url:string|null}>('check_app_update');setNotice(result.available?t('vcUpdateAvailable')+' '+result.version:t('vcNoUpdate'));setReleaseUrl(result.available?result.url:null);})}>{t('vcCheckApp')}</button>
          <button disabled={busy} onClick={()=>void run(async()=>{const value=await invoke<ModelUpdate>('check_model_update');setUpdate(value);setNotice(value.available?t('vcUpdateAvailable'):t('vcNoUpdate'));})}>{t('vcCheckModel')}</button>
        </div>
        {releaseUrl && <button onClick={()=>void run(async()=>{await invoke('copy_text',{text:releaseUrl});setNotice(t('vcCopied'));})}>{t('vcCopyReleaseLink')}</button>}
        {update?.available && <button disabled={busy||recording} onClick={()=>void run(async()=>{await invoke('install_model_update',{expectedSha:update.sha});setUpdate(null);setNotice(t('vcModelRestart'));})}>{t('vcInstallModel')} ({(update.size/1024/1024).toFixed(1)} MB)</button>}
        <label>{t('vcCloudModel')}<input dir="ltr" value={model} disabled={busy} onChange={event=>setModel(event.target.value)} /></label>
        <label>{t('vcApiKey')}<input type="password" autoComplete="off" dir="ltr" value={key} disabled={busy} onChange={event=>setKey(event.target.value)} placeholder={status.hasKey?'••••••••':''}/></label>
        <button disabled={busy} onClick={()=>void configure(true)}>{t('vcSaveOnline')}</button>
        <p className="hint">{t('vcCloudHint')}</p>
        <div className="actions">
          {(['grammar','formal','translate'] as const).map(preset=><button key={preset} disabled={busy||recording||!status.hasKey||!text.trim()} onClick={()=>void run(async()=>{setPreview(await invoke<string>('edit_text_online',{text,preset}));})}>{t(preset==='grammar'?'vcCloudGrammar':preset==='formal'?'vcCloudFormal':'vcCloudTranslate')}</button>)}
          <button disabled={busy||recording||!status.hasKey} onClick={()=>void run(upload)}>{t('vcUploadAudio')}</button>
        </div>
        {preview && <>
          <label>{t('vcCloudPreview')}<textarea value={preview} onChange={event=>setPreview(event.target.value)} /></label>
          <button disabled={busy||recording} onClick={()=>void run(async()=>{setPrevious(text);onApply(preview);await invoke('copy_text',{text:preview});setNotice(t('vcCopied'));setPreview('');})}>{t('vcApplyCloud')}</button>
        </>}
        {previous!==null && <button disabled={busy||recording} onClick={()=>{onApply(previous);setPrevious(null);}}>{t('vcUndoCloud')}</button>}
      </>}
      {busy && <p className="hint" role="status">{t('vcOnlineWorking')}</p>}
      {error && <p className="error" role="alert">{error}</p>}
      {notice && <p className="notice" role="status">{notice}</p>}
    </div>
  </details>;
}
