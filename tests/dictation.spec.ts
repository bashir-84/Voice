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


test('online actions are opt-in and cloud previews preserve the local original until applied',async ({page})=>{
 await page.goto('/tests/fixture.html');
 await expect(page.getByRole('button',{name:'شروع ضبط',exact:true})).toBeEnabled();
 await page.getByText('امکانات آنلاین اختیاری',{exact:true}).click();
 const networkBefore=await page.evaluate(()=>(window as any).voiceclipTest.calls.filter((c:any)=>['check_app_update','check_model_update','edit_text_online','transcribe_file_online'].includes(c.command)));
 expect(networkBefore).toHaveLength(0);
 await page.getByRole('textbox').first().fill('متن محلی');
 await page.getByLabel('فعال‌کردن امکانات آنلاین برای این اجرا').check();
 await page.getByRole('button',{name:'بررسی آپدیت برنامه',exact:true}).click();
 await expect(page.getByText('نسخه جدیدتری برای دریافت نیست.',{exact:true})).toBeVisible();
 await page.getByLabel('کلید Gemini API — فقط در حافظه این اجرا').fill('test-key-not-real');
 await page.getByRole('button',{name:'اعمال کلید و مدل برای این اجرا',exact:true}).click();
 await page.getByRole('button',{name:'ارسال متن برای اصلاح نگارش',exact:true}).click();
 await expect(page.getByRole('textbox').first()).toHaveValue('متن محلی');
 await page.getByRole('button',{name:'استفاده از نتیجه و کپی',exact:true}).click();
 await expect(page.getByRole('textbox').first()).toHaveValue('Cloud corrected text.');
 await page.getByRole('button',{name:'بازگرداندن متن قبلی',exact:true}).click();
 await expect(page.getByRole('textbox').first()).toHaveValue('متن محلی');
 await page.getByLabel('فعال‌کردن امکانات آنلاین برای این اجرا').uncheck();
 await expect(page.getByRole('button',{name:'بررسی آپدیت برنامه',exact:true})).toHaveCount(0);
});
