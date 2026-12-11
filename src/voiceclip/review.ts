type Suggestion = { start: number; end: number; replacement: string };

// Deliberately limited rules. No change is applied without an explicit click.
const rules = [
  { pattern: /\b(?:teh|recieve|seperate|definately|occured)\b/g, replacement: (word: string) =>
    ({teh: 'the', recieve: 'receive', seperate: 'separate', definately: 'definitely', occured: 'occurred'} as Record<string, string>)[word] },
  { pattern: /(?<![\p{L}\p{N}‌])(?:می باشد|می شود|نمی شود|می توانم|نمی توانم)(?![\p{L}\p{N}‌])/gu, replacement: (word: string) => word.replace(' ', '‌') },
  { pattern: /(?<![\p{L}\p{N}‌])گوشه(?=\s+ذخیره\s+(?:کن|کردم|کنید)(?![\p{L}\p{N}‌]))/gu, replacement: () => 'پوشه' },
];

export function findReviewSuggestions(text: string): Suggestion[] {
  const results: Suggestion[] = [];
  const protectedRanges = [...text.matchAll(/https?:\/\/\S+|\S+@\S+|`[^`]*`|\p{L}:\\\S+/gu)];
  for (const { pattern, replacement } of rules) {
    for (const match of text.matchAll(pattern)) {
      const start = match.index!;
      const end = start + match[0].length;
      if (protectedRanges.some(range => start < range.index! + range[0].length && end > range.index!)) continue;
      if (pattern.source.includes('گوشه') && !/(?:فایل|سند)\s+(?:را|رو)\s+(?:در|توی)\s*$/u.test(text.slice(Math.max(0, start - 48), start))) continue;
      results.push({ start, end, replacement: replacement(match[0]) });
    }
  }
  return results.sort((a, b) => a.start - b.start);
}
