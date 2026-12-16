/** What a reply box toolbar button does to the text. */
export type Format = 'bold' | 'italic' | 'quote' | 'link' | 'code' | 'spoiler';

/**
 * Wraps the selection (`start`..`end`) in Markdown or a forum tag. Returns the new text and the range to select
 * after it: the wrapped text, or the placeholder put in when nothing was selected.
 */
export function applyFormat(value: string, start: number, end: number, format: Format): { value: string; start: number; end: number } {
  const picked = value.slice(start, end);
  const around = (before: string, after: string, placeholder: string) => {
    const inner = picked || placeholder;
    return { value: value.slice(0, start) + before + inner + after + value.slice(end), start: start + before.length, end: start + before.length + inner.length };
  };
  switch (format) {
    case 'bold': return around('**', '**', 'bold text');
    case 'italic': return around('_', '_', 'italic text');
    case 'spoiler': return around('[spoiler]', '[/spoiler]', 'hidden text');
    case 'code': return around('\n```\n', '\n```\n', 'code');
    case 'link': {
      // Selected text becomes the link text, and "url" is selected to type over.
      // `[`, `]` and line breaks would end the link text early; `\` is escaped too, so it can't undo an escape.
      const text = picked ? picked.replace(/[\\[\]]/g, '\\$&').replace(/\s*\n\s*/g, ' ') : 'text';
      const before = `${value.slice(0, start)}[${text}](`;
      return { value: `${before}url)${value.slice(end)}`, start: before.length, end: before.length + 3 };
    }
    case 'quote': {
      const quoted = (picked || 'quote').split('\n').map((line) => `> ${line}`).join('\n');
      const lead = start > 0 && value[start - 1] !== '\n' ? '\n' : '';
      return { value: value.slice(0, start) + lead + quoted + '\n' + value.slice(end), start: start + lead.length, end: start + lead.length + quoted.length };
    }
  }
}
