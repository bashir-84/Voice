import { test, expect } from '@playwright/test';

test('live transcript excludes another session, final result replaces provisional words, and language locks during recording', async ({page}) => {
  await page.goto('/tests/fixture.html');
  const start = page.getByRole('button', {name:'شروع ضبط', exact:true});
  await expect(start).toBeEnabled();
  await start.click();
  await expect(page.getByRole('button', {name:'English', exact:true})).toBeDisabled();
  await page.evaluate(async () => {
    const test = (window as any).voiceclipTest;
    await test.emit('asr://partial', {sessionId:'old', open:[{text:'wrong',start:0,end:1,join:false}], tail:[]});
  });
  await expect(page.getByRole('textbox').first()).toHaveValue('');
  await page.evaluate(async () => {
    await (window as any).voiceclipTest.emit('asr://partial', {sessionId:'current',open:[{text:'سلام',start:0,end:1,join:false}],tail:[]});
  });
  await expect(page.getByRole('textbox').first()).toHaveValue('سلام');
  await page.getByRole('button',{name:'توقف و کپی',exact:true}).click();
  await expect(page.getByRole('textbox').first()).toHaveValue('سلام دنیا.');
  await expect(page.getByRole('button',{name:'English',exact:true})).toBeEnabled();
  await page.getByRole('textbox').first().fill('متن ویرایش‌شده');
  await page.getByRole('button',{name:'کپی متن',exact:true}).click();
  const copied = await page.evaluate(() => (window as any).voiceclipTest.calls.filter((c: any) => c.command === 'copy_text').at(-1));
  expect(copied.args.text).toBe('متن ویرایش‌شده');
});

test('manual English selection changes transcript direction and the floating UI handles cancellation',async ({page}) => {
  await page.goto('/tests/fixture.html?window=quick-dictation');
  const english=page.getByRole('button',{name:'English',exact:true});
  await expect(english).toBeEnabled();
  await english.click();
  const start=page.getByRole('button',{name:'Start recording',exact:true});
  await expect(start).toBeEnabled();
  await expect(page.getByRole('textbox')).toHaveAttribute('dir','ltr');
  await start.click();
  await page.getByRole('button',{name:'Cancel',exact:true}).click();
  await expect(page.getByRole('button',{name:'Start recording',exact:true})).toBeEnabled();
  const copied=await page.evaluate(() => (window as any).voiceclipTest.calls.filter((c: any) => c.command === 'copy_text'));
  expect(copied).toHaveLength(0);
});
