import { test, expect } from '@playwright/test';

test('live transcript excludes another session, final result replaces provisional words, and language locks during recording', async ({page}) => {
  await page.goto('/tests/fixture.html');
  const start = page.getByRole('button', {name:'شروع ضبط', exact:true});
  await expect(start).toBeEnabled();
  await start.click();
  await expect(page.getByRole('button', {name:'English', exact:true})).toBeDisabled();
  await page.evaluate(async () => {
    const test = (window as any).voiceclipTest;
    await test.emit('voiceclip://dictation-preview', {sessionId:'old', text:'wrong', preferredLanguage:'en'});
  });
  await expect(page.getByRole('textbox').first()).toHaveValue('');
  await page.evaluate(async () => {
    await (window as any).voiceclipTest.emit('voiceclip://dictation-preview', {sessionId:'current', text:'سلام', preferredLanguage:'fa'});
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

test('older development executables still display live partial and committed words', async ({page}) => {
  await page.goto('/tests/fixture.html');
  await page.getByRole('button', {name:'شروع ضبط', exact:true}).click();
  const editor = page.getByRole('textbox').first();
  await page.evaluate(() => (window as any).voiceclipTest.emit('asr://partial', {
    sessionId: 'current', open: [{text:'سلام', start:0, end:1, join:false}], tail: [],
  }));
  await expect(editor).toHaveValue('سلام');
  await page.evaluate(() => (window as any).voiceclipTest.emit('asr://commit', {
    sessionId: 'current', words: [{text:'سلام دنیا', start:0, end:1, join:false}],
  }));
  await expect(editor).toHaveValue('سلام دنیا');
  await page.evaluate(async () => {
    const test = (window as any).voiceclipTest;
    await test.emit('voiceclip://dictation-preview', {
      sessionId: 'current', text: 'متن اصلاح‌شده', preferredLanguage: 'fa',
    });
    await test.emit('asr://partial', {
      sessionId: 'current', open: [{text:'متن قدیمی', start:1, end:2, join:false}], tail: [],
    });
  });
  await expect(editor).toHaveValue('متن اصلاح‌شده');
});

test('spoken language mode defaults to locked and can be saved as preferred', async ({page}) => {
  await page.goto('/tests/fixture.html');
  await page.getByRole('button', {name:'تنظیمات', exact:true}).click();
  const mode = page.getByLabel('رفتار فرمان تغییر زبان');
  await expect(mode).toHaveValue('strict');
  await expect(mode).toHaveAccessibleDescription(/همچنان هر دو زبان را بررسی می‌کند/);
  await mode.selectOption('preferred');
  await expect(mode).toHaveValue('preferred');
  await expect.poll(() => page.evaluate(() => (window as any).voiceclipTest.calls
    .find((entry: any) => entry.command === 'update_recognition_settings')?.args.settings.strictVoiceSwitch)).toBe(false);
});

test('floating capsule updates the language preference without changing the displayed transcript', async ({page}) => {
  await page.goto('/tests/fixture.html?window=quick-dictation');
  const badge = page.locator('.capsule-language');
  await expect(badge).toHaveText('FA');
  await page.evaluate(async () => {
    const test = (window as any).voiceclipTest;
    await test.emit('quick-dictation://started', 'current');
    await test.emit('voiceclip://dictation-preview', {
      sessionId: 'current', text: 'این متن را درست کن. Save the report.', preferredLanguage: 'en', languageLocked: true,
    });
  });
  await expect(badge).toHaveText('EN');
  await expect(badge).toHaveAccessibleName('زبان قطعی دیکته، انگلیسی');
  await expect(page.locator('.capsule-caption')).toHaveText('این متن را درست کن. Save the report.');
  await page.evaluate(() => (window as any).voiceclipTest.emit('voiceclip://dictation-preview', {
    sessionId: 'current', text: 'این متن را درست کن. Save the report.', preferredLanguage: 'fa',
  }));
  await expect(badge).toHaveText('FA');
  await page.keyboard.press('Escape');
  await expect(page.locator('.preview-stop')).toBeDisabled();
});

test('online actions are opt-in and cloud previews preserve the local original until applied',async ({page})=>{
 await page.goto('/tests/fixture.html');
 await expect(page.getByRole('button',{name:'شروع ضبط',exact:true})).toBeEnabled();
 await page.getByText('امکانات آنلاین اختیاری',{exact:true}).click();
 const networkBefore=await page.evaluate(()=>(window as any).voiceclipTest.calls.filter((c:any)=>['check_stable_update','check_model_update','edit_text_online','transcribe_file_online'].includes(c.command)));
 expect(networkBefore).toHaveLength(0);
 await page.getByRole('textbox').first().fill('متن محلی');
 await page.getByLabel('فعال‌کردن امکانات آنلاین برای این اجرا').check();
 await page.getByLabel('کلید Gemini API — فقط در حافظه این اجرا').fill('test-key-not-real');
 await page.getByRole('button',{name:'اعمال کلید و مدل برای این اجرا',exact:true}).click();
 await page.getByRole('button',{name:'ارسال متن برای اصلاح نگارش',exact:true}).click();
 await expect(page.getByRole('textbox').first()).toHaveValue('متن محلی');
 await page.getByRole('button',{name:'استفاده از نتیجه و کپی',exact:true}).click();
 await expect(page.getByRole('textbox').first()).toHaveValue('Cloud corrected text.');
 await page.getByRole('button',{name:'بازگرداندن متن قبلی',exact:true}).click();
 await expect(page.getByRole('textbox').first()).toHaveValue('متن محلی');
 await page.getByLabel('فعال‌کردن امکانات آنلاین برای این اجرا').uncheck();
});

test('stable updates require consent for startup checks and show the settings indicator', async ({page}) => {
  await page.goto('/tests/fixture.html');
  await page.locator('.main-settings').click();
  await page.locator('.online-settings > summary').click();
  const checkAtStartup = page.getByLabel('بررسی نسخهٔ رسمی هنگام باز کردن برنامه');
  await expect(checkAtStartup).not.toBeChecked();
  await expect(page.locator('.settings-update-dot')).toHaveCount(0);
  await page.getByRole('button', {name:'بررسی به‌روزرسانی', exact:true}).click();
  await expect(page.getByText('Stable release notes')).toBeVisible();
  await expect(page.locator('.settings-update-dot')).toBeVisible();
  await checkAtStartup.check();
  await page.reload();
  await expect(page.locator('.settings-update-dot')).toBeVisible();
});
