import { describe, expect, it } from 'vitest';
import { mentionsMe, renderMessage } from './markup';
import { expandOccurrences, monthGrid } from '@/features/calendar/dates';
const opts = { meHandle: 'kestrel', emotes: new Set(['o7']) };
describe('message markup', () => {
    it('renders markdown, mentions and emotes', () => {
        const html = renderMessage('**hi** @Kestrel :o7: :nope:', 'markdown', opts);
        expect(html).toContain('<strong>hi</strong>');
        expect(html).toContain('class="mu-mention"');
        expect(html).toContain('class="mu-emote"');
        expect(html).toContain(':nope:');
    });
    it('renders BBCode', () => { expect(renderMessage('[b]bold[/b]', 'bbcode', opts)).toMatch(/<(b|strong)>bold<\/(b|strong)>/); });
    it('renders semantic BBCode formatting', () => {
        expect(renderMessage('[b]bold[/b]', 'bbcode', opts)).toBe('<strong>bold</strong>');
        expect(renderMessage('[i]italic[/i]', 'bbcode', opts)).toBe('<em>italic</em>');
        expect(renderMessage('[u]underline[/u]', 'bbcode', opts)).toBe('<u>underline</u>');
        expect(renderMessage('[s]strike[/s]', 'bbcode', opts)).toBe('<s>strike</s>');
        expect(renderMessage('[code]code[/code]', 'bbcode', opts)).toBe('<code>code</code>');
    });
    it('renders nested BBCode formatting', () => {
        expect(renderMessage('[b][i]text[/i][/b]', 'bbcode', opts))
            .toBe('<strong><em>text</em></strong>');
    });
    it('never passes through raw HTML or scripts', () => {
        expect(renderMessage('<img src=x onerror=alert(1)>', 'markdown', opts)).not.toContain('<img');
        expect(renderMessage('[url=javascript:alert(1)]x[/url]', 'bbcode', opts)).not.toContain('javascript:');
    });
    it('detects mentions of the current user', () => { expect(mentionsMe('hey @kestrel', 'kestrel')).toBe(true); expect(mentionsMe('kestrel', 'kestrel')).toBe(false); });
});
describe('calendar dates', () => {
    it('builds a Monday-first month grid in whole weeks', () => {
        const g = monthGrid(new Date(2026, 11, 1));
        expect(g.length % 7).toBe(0);
        expect(g[0].date.getDay()).toBe(1);
    });
    it('expands weekly recurrence', () => {
        const e = { id: 'e', start: new Date(2026, 11, 5, 18).toISOString(), recurrence: 'weekly' };
        expect(expandOccurrences([e], new Date(2026, 11, 12))).toHaveLength(1);
        expect(expandOccurrences([e], new Date(2026, 11, 13))).toHaveLength(0);
        expect(expandOccurrences([e], new Date(2026, 11, 1))).toHaveLength(0);
    });
});
