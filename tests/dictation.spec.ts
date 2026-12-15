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
  await expect(page.locator('.review-preview p')).toHaveText('سلام');
  await expect(page.getByRole('textbox').first()).toHaveValue('');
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
  const editor = page.locator('.review-preview p');
  await page.evaluate(() => (window as any).voiceclipTest.emit('asr://partial', {
    sessionId: 'current', open: [{text:'سلام', start:0, end:1, join:false}], tail: [],
  }));
  await expect(editor).toHaveText('سلام');
  await page.evaluate(() => (window as any).voiceclipTest.emit('asr://commit', {
    sessionId: 'current', words: [{text:'سلام دنیا', start:0, end:1, join:false}],
  }));
  await expect(editor).toHaveText('سلام دنیا');
  await page.evaluate(async () => {
    const test = (window as any).voiceclipTest;
    await test.emit('voiceclip://dictation-preview', {
      sessionId: 'current', text: 'متن اصلاح‌شده', preferredLanguage: 'fa',
    });
    await test.emit('asr://partial', {
      sessionId: 'current', open: [{text:'متن قدیمی', start:1, end:2, join:false}], tail: [],
    });
  });
  await expect(editor).toHaveText('متن اصلاح‌شده');
});

test('spoken language mode defaults to locked and can be saved as preferred', async ({page}) => {
  await page.goto('/tests/fixture.html');
  await page.getByRole('button', {name:'تنظیمات', exact:true}).click();
  await page.locator('.settings-rail').getByRole('button',{name:'زبان',exact:true}).click();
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
  await badge.click();
  expect(await page.evaluate(() => (window as any).voiceclipTest.calls.find((c:any) => c.command === 'switch_dictation_language')?.args))
    .toEqual({sessionId:'current', language:'fa'});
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

test('compact settings capture a shortcut, reject conflicts, and share colors with the capsule', async ({page, context}) => {
  await page.goto('/tests/fixture.html');
  await page.locator('.main-settings').click();
  await expect(page.getByText('امکانات آنلاین اختیاری')).toHaveCount(0);
  await page.locator('.settings-rail').getByRole('button',{name:'دیکتهٔ سریع',exact:true}).click();
  const quick = page.locator('.settings-card').filter({ has: page.getByText('دیکتهٔ سریع', {exact:true}) });
  const shortcut = quick.locator('input[readonly]');
  await shortcut.focus();
  await page.keyboard.down('Control');
  await expect(shortcut).toHaveValue('Ctrl');
  await page.keyboard.up('Control');
  await shortcut.press('Control+a');
  await expect(shortcut).toHaveValue('Ctrl+A');
  await quick.getByRole('button').click();
  await expect(page.getByRole('alert')).toContainText('reserved');
  await shortcut.press('Control+Shift+K');
  await expect(shortcut).toHaveValue('Ctrl+Shift+K');
  await quick.getByRole('button').click();
  await expect(page.getByRole('alert')).toHaveCount(0);

  const capsule = await context.newPage();
  await capsule.goto('/tests/fixture.html?window=quick-dictation');
  await page.locator('.settings-rail').getByRole('button',{name:'ظاهر',exact:true}).click();
  await page.getByLabel('زمینهٔ پنل‌ها').fill('#dfddff');
  await expect(page.locator('.desktop-settings')).toHaveCSS('background-color', 'rgb(223, 221, 255)');
  await expect.poll(() => capsule.locator('.dictation-capsule').evaluate(el => {
    const ctx = document.createElement('canvas').getContext('2d')!;
    ctx.fillStyle = getComputedStyle(el).backgroundColor;
    ctx.fillRect(0, 0, 1, 1);
    return Array.from(ctx.getImageData(0, 0, 1, 1).data);
  })).toEqual([223, 221, 255, 255]);
  await page.getByRole('button', {name:'بازنشانی رنگ‌ها'}).click();
  await expect.poll(() => capsule.locator('.dictation-capsule').evaluate(el => {
    const ctx = document.createElement('canvas').getContext('2d')!;
    ctx.fillStyle = getComputedStyle(el).backgroundColor;
    ctx.fillRect(0, 0, 1, 1);
    return Array.from(ctx.getImageData(0, 0, 1, 1).data);
  })).toEqual([230, 229, 199, 255]);
});

test('history settings persist the display limit and selected history can be deleted', async ({page}) => {
  await page.goto('/tests/fixture.html');
  await page.locator('.main-settings').click();
  await page.locator('.settings-rail').getByRole('button',{name:'تاریخچه و پوشه‌ها',exact:true}).click();
  await page.getByLabel('تعداد ضبط‌ها در هر صفحه').fill('240');
  await page.locator('.settings-card:visible form button[type=submit]').click();
  const calls = () => page.evaluate(() => (window as any).voiceclipTest.calls);
  await expect.poll(async () => (await calls()).find((call: any) => call.command === 'set_history_limit')?.args.limit).toBe(240);
  await page.getByRole('button', {name:'باز کردن پوشهٔ ضبط‌ها'}).click();
  await expect.poll(async () => (await calls()).some((call: any) => call.command === 'open_recordings_folder')).toBe(true);
  await page.getByRole('button', {name:'تاریخچه',exact:true}).click();
  const row = page.locator('.recording-row');
  await expect(row).toContainText('32 KB');
  await expect(row.locator('.recording-meta')).toHaveCSS('direction', 'ltr');
  await row.getByRole('checkbox').check();
  page.once('dialog', dialog => dialog.accept());
  await page.getByRole('button', {name:/حذف انتخاب‌شده‌ها/}).click();
  await expect(row).toHaveCount(0);

  await page.getByRole('button', {name:'جلسه',exact:true}).click();
  await page.getByText('حذف جلسات ذخیره‌شده', {exact:true}).click();
  await page.getByRole('checkbox', {name:'جلسهٔ آزمایشی'}).check();
  page.once('dialog', dialog => dialog.accept());
  await page.getByRole('button', {name:'حذف انتخاب‌شده‌ها',exact:true}).click();
  await expect(page.getByText('حذف جلسات ذخیره‌شده',{exact:true})).toHaveCount(0);
});

test('stable updates require consent for startup checks and show the settings indicator', async ({page}) => {
  await page.goto('/tests/fixture.html');
  await page.locator('.main-settings').click();
  await page.locator('.settings-rail').getByRole('button',{name:'به‌روزرسانی'}).click();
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

test('manual review preserves structured text and JS offsets', async () => {
  const {findReviewSuggestions} = await import('../src/voiceclip/review');
  const original = '🎤 من می خواهم  بنویسم . v1.0.1 12:45 https://example.com/123';
  let text = original;
  for (const edit of findReviewSuggestions(text, 'persian').reverse()) {
    text = text.slice(0, edit.start) + edit.replacement + text.slice(edit.end);
  }
  expect(text).toEqual('🎤 من می‌خواهم بنویسم. v1.0.1 12:45 https://example.com/123');
  expect(findReviewSuggestions(text)).toEqual([]);
});

test('speech language stays independent and typing survives previews', async ({page}) => {
  await page.goto('/tests/fixture.html');
  await page.getByRole('button', {name:'English',exact:true}).click();
  await page.getByRole('button',{name:'شروع ضبط',exact:true}).click();
  const editor = page.getByRole('textbox').first();
  await editor.fill('یادداشت');
  for (const text of ['Hello', 'Hello again']) {
    await page.evaluate(text => (window as any).voiceclipTest.emit('voiceclip://dictation-preview',
      {sessionId:'current',text,preferredLanguage:'en'}),text);
    await expect(page.locator('.review-preview p')).toHaveText(text);
    await expect(editor).toHaveValue('یادداشت');
  }
  await page.getByRole('button',{name:'توقف و کپی',exact:true}).click();
  await expect(editor).toHaveValue(/یادداشت/);
});
