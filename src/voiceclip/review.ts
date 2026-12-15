type Suggestion = { start: number; end: number; replacement: string; confirm?: boolean };

// Deliberately limited rules. No change is applied without an explicit click.
const rules = [
  { pattern: /\b(?:teh|recieve|seperate|definately|occured)\b/g, replacement: (word: string) =>
    ({teh: 'the', recieve: 'receive', seperate: 'separate', definately: 'definitely', occured: 'occurred'} as Record<string, string>)[word] },
  { pattern: /(?<![\p{L}\p{N}‌])(?:ن?م[یي] +(?:باشد|شود|توانم|خواهم|[کك]نم|روم)|نرم +افزار)(?![\p{L}\p{N}‌])/gu, replacement: (word: string) => word.replace(/ +/, '‌').replace(/ي/g, 'ی').replace(/ك/g, 'ک') },
  { pattern: /[\p{Script=Arabic}‌]*[يك][\p{Script=Arabic}‌]*/gu, replacement: (word: string) => word.replace(/ي/g, 'ی').replace(/ك/g, 'ک') },
  { pattern: /(?<=[\p{Script=Arabic}]) +(?=[،؛؟.!])/gu, replacement: () => '' },
  { pattern: /(?<=[\p{Script=Arabic}][،؛؟.!])(?=[\p{Script=Arabic}])/gu, replacement: () => ' ' },
  { pattern: /(?<=[\p{Script=Arabic}]) {2,}(?=[\p{Script=Arabic}])/gu, replacement: () => ' ' },
  { pattern: /(?<![\p{L}\p{N}‌])گوشه(?=\s+ذخیره\s+(?:کن|کردم|کنید)(?![\p{L}\p{N}‌]))/gu, replacement: () => 'پوشه' },
];

export function findReviewSuggestions(text: string, digits: 'keep' | 'latin' | 'persian' = 'keep', fillers = false): Suggestion[] {
  const results: Suggestion[] = [];
  const protectedRanges = [...text.matchAll(/https?:\/\/\S+|\S+@\S+|```[\s\S]*?```|`[^`]*`|\p{L}:\\\S+|(?:[\w.-]+[\\/])+[\w.-]+|(?:v?[\p{Nd}]+[.:/\-])+[\p{Nd}]+|\+?[\p{Nd}](?:[ ()\-]*[\p{Nd}]){6,}|(?:www\.|ftp:\/\/)\S+|(?:[\p{L}\p{N}_-]+\.)+[a-z][a-z0-9]{0,15}\b|^(?:\t| {4,})[^\r\n]*|\d{1,3}(?:[,٬]\d{3})+(?:[.٫]\d+)?|[\p{Nd}]+[٫][\p{Nd}]+/gimu)];
  const digitRule = { pattern: /[\p{Nd}]+/gu, replacement: (word: string) => word.replace(/[0-9۰-۹٠-٩]/g, digit => {
    const value = '0123456789۰۱۲۳۴۵۶۷۸۹٠١٢٣٤٥٦٧٨٩'.indexOf(digit) % 10;
    return (digits === 'persian' ? '۰۱۲۳۴۵۶۷۸۹' : '0123456789')[value];
  }) };
  for (const { pattern, replacement } of digits === 'keep' ? rules : [...rules, digitRule]) {
    for (const match of text.matchAll(pattern)) {
      const start = match.index!;
      const end = start + match[0].length;
      if (protectedRanges.some(range => start < range.index! + range[0].length && end > range.index!)) continue;
      if (pattern.source.includes('گوشه') && !/(?:فایل|سند)\s+(?:را|رو)\s+(?:در|توی)\s*$/u.test(text.slice(Math.max(0, start - 48), start))) continue;
      if (results.some(item => start === item.start || (start < item.end && end > item.start))) continue;
      const value = replacement(match[0]);
      if (value !== match[0]) results.push({ start, end, replacement: value });
    }
  }
  if (fillers) {
    for (const match of text.matchAll(/(?<![\p{L}\p{N}‌])(?:اِمم|اِه) +(?=[\p{Script=Arabic}])/gu)) {
      const start = match.index!;
      const end = start + match[0].length;
      if (protectedRanges.some(range => start < range.index! + range[0].length && end > range.index!)) continue;
      if (results.some(item => start === item.start || (start < item.end && end > item.start))) continue;
      results.push({ start, end, replacement: '', confirm: true });
    }
  }
  return results.sort((a, b) => a.start - b.start);
}
