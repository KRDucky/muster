import { describe, expect, it } from 'vitest';
import { inviteLink, parseInvite } from './inviteLink';

describe('invite links', () => {
  it('reads the server and code from a link', () => {
    expect(parseInvite('https://a.example/invite/AbC123')).toEqual({ origin: 'https://a.example', code: 'AbC123' });
    expect(parseInvite('  a.example:8443/invite/x_y-z1 ')).toEqual({ origin: 'https://a.example:8443', code: 'x_y-z1' });
    expect(parseInvite('http://localhost:8080/invite/abcd')).toEqual({ origin: 'http://localhost:8080', code: 'abcd' });
  });

  it('takes a bare code without a server', () => {
    expect(parseInvite('AbC123')).toEqual({ code: 'AbC123' });
  });

  it('refuses anything else', () => {
    for (const bad of ['', 'abc', 'https://a.example/other/x1234', 'https://a.example/invite/', 'https://a.example/invite/ab cd', 'javascript:alert(1)', 'https://u:p@a.example/invite/abcd']) {
      expect(parseInvite(bad), bad).toBeNull();
    }
  });

  it('builds a link on the community\'s own server', () => {
    expect(inviteLink('https://a.example', 'AbC123')).toBe('https://a.example/invite/AbC123');
  });
});
