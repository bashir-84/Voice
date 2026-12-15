import {test,expect} from '@playwright/test';
for (const lang of ['fa','en']) test(lang,async ({page})=>{
  await page.addInitScript(lang=>localStorage.setItem('voiceclip_ui_lang',lang),lang);
  await page.goto('/tests/fixture.html');
  await page.locator('.main-settings').click();
  for(const width of [840,520]){
    await page.setViewportSize({width,height:680});
    for(const index of [3,2,8,9,10]){
      await page.locator('.settings-rail button').nth(index).click();
      const section=page.locator('.desktop-settings');
      if(index===2) {
        for(const summary of await section.locator('details summary:visible').all()) if(!await summary.evaluate(el=>el.parentElement!.hasAttribute("open"))) await summary.click();
        await expect(section.locator('fieldset li:visible')).toHaveCount(2);
      }
      if(index===3 || index===2) await section.screenshot({path:'test-results/'+lang+width+'-'+index+'.png'});
      expect(await section.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
      for(const check of await section.locator('input[type=checkbox]:visible').all()){
        expect((await check.boundingBox())?.width).toBe(19);
      }
    }
  }
});
