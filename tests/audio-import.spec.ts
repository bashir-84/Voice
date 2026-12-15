import { test, expect } from '@playwright/test';

test('audio queue handles retry, selection, cancellation, export and history', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('voiceclip_ui_lang', 'en'));
  await page.goto('/tests/fixture.html');
  await page.getByRole('button', { name: 'Audio file', exact: true }).click();
  const picker = page.locator('input[type=file][multiple]');
  const choose = page.getByRole('button', { name: 'Add files' });
  const queue = page.getByRole('table', { name: 'Audio conversion queue' });
  const row = (name: string) => queue.getByRole('row').filter({ hasText: name });
  const convert = (name: string) => row(name).getByRole('button', { name: 'Convert', exact: true });
  await expect(choose).toBeEnabled();

  await picker.setInputFiles({ name: 'broken.wav', mimeType: 'audio/wav', buffer: Buffer.from('bad audio') });
  await convert('broken.wav').click();
  await expect(row('broken.wav').getByRole('alert')).toContainText('Could not decode');
  await row('broken.wav').getByRole('button', { name: 'Remove broken.wav' }).click();
  await expect(choose).toBeEnabled();

  const wav = Buffer.alloc(44 + 3200);
  wav.write('RIFF', 0); wav.writeUInt32LE(wav.length - 8, 4);
  wav.write('WAVEfmt ', 8); wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22);
  wav.writeUInt32LE(16000, 24); wav.writeUInt32LE(32000, 28);
  wav.writeUInt16LE(2, 32); wav.writeUInt16LE(16, 34);
  wav.write('data', 36); wav.writeUInt32LE(3200, 40);
  const valid = { name: 'sample.wav', mimeType: 'audio/wav', buffer: wav };

  await picker.setInputFiles(valid);
  await convert('sample.wav').click();
  await expect(row('sample.wav').getByRole('alert')).toContainText('Temporary model failure');
  await expect(choose).toBeEnabled();
  await row('sample.wav').getByRole('button', { name: 'Retry' }).click();
  const transcript = page.getByRole('textbox', { name: 'Audio transcript' });
  await expect(transcript).toHaveValue('Recovered transcript.');
  await transcript.fill('Edited transcript.');
  await page.getByRole('combobox', { name: 'Export format' }).selectOption('html');
  await page.getByRole('button', { name: 'Save as file' }).click();
  await expect(page.getByText('File saved.')).toBeVisible();
  expect(await page.evaluate(() => (window as any).voiceclipTest.calls.find(
    (entry: {command: string}) => entry.command === 'export_audio_transcript',
  ).args)).toEqual({ name: 'sample.wav', text: 'Edited transcript.', format: 'html' });

  await picker.setInputFiles({ ...valid, name: 'cancel-me.wav' });
  await convert('cancel-me.wav').click();
  await page.waitForFunction(() => (window as any).voiceclipTest.calls.filter(
    (entry: {command: string}) => entry.command === 'transcribe_staged_wave',
  ).length === 3);
  const progress = (stage: string, fraction: number) => page.evaluate(async ({stage, fraction}) => {
    const mock = (window as any).voiceclipTest;
    const {id} = mock.calls.filter((call: any) => call.command === 'transcribe_staged_wave').at(-1).args;
    await mock.emit('voiceclip://audio-file-progress', {id, stage, progress: fraction});
  }, {stage, fraction});
  await progress('model', 0);
  await expect(row('cancel-me.wav')).toContainText('Preparing model');
  await progress('speech', 0.6);
  await expect(row('cancel-me.wav')).toContainText('Recognizing speech');
  await expect(row('cancel-me.wav')).toContainText('61%');
  await progress('waiting', 0);
  await expect(row('cancel-me.wav')).toContainText('Waiting for dictation');
  await expect(row('cancel-me.wav')).toContainText('61%');
  await expect(row('sample.wav')).toContainText('100%');
  await expect(choose).toBeEnabled();
  await picker.setInputFiles(['second.wav', 'third.wav', 'remove-me.wav'].map(name => ({ ...valid, name })));
  await row('second.wav').getByRole('checkbox').check();
  await row('third.wav').getByRole('checkbox').check();
  await page.getByRole('button', { name: 'Convert selected' }).click();
  await expect(row('second.wav')).toContainText('Queued');
  await expect(row('third.wav')).toContainText('Queued');
  await row('cancel-me.wav').getByRole('button', { name: 'Cancel', exact: true }).click();
  await expect(row('cancel-me.wav')).toContainText('Cancelled');
  await expect(row('second.wav')).toContainText('Completed');
  await expect(row('third.wav')).toContainText('Completed');
  await expect(transcript).toHaveValue('Edited transcript.');

  await queue.getByRole('checkbox', { name: 'Select all files' }).check();
  await row('sample.wav').getByRole('checkbox').uncheck();
  await page.getByRole('button', { name: /Remove selected/ }).click();
  await expect(row('remove-me.wav')).toHaveCount(0);
  await expect(row('sample.wav')).toContainText('Completed');

  await picker.setInputFiles(['one.wav', 'two.wav'].map(name => ({ ...valid, name })));
  await page.getByRole('button', { name: 'Convert all' }).click();
  await expect(row('one.wav')).toContainText('Completed');
  await expect(row('two.wav')).toContainText('Completed');
  await row('two.wav').getByRole('button', { name: 'Open transcript' }).click();
  await expect(transcript).toHaveValue('Recovered transcript.');
  await page.reload();
  await page.getByRole('button', { name: 'Audio file', exact: true }).click();
  await page.getByRole('button', { name: /^sample\.wav/ }).click();
  await expect(transcript).toHaveValue('Edited transcript.');
  await page.getByRole('button', { name: 'Add transcript to editor' }).click();
  await expect(page.getByRole('textbox').first()).toHaveValue('Edited transcript.');
});
