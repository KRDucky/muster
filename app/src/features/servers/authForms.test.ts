import { describe, expect, it } from 'vitest';
import { describeProblem, normalizeSecondFactor, passwordProblem, safeAccent, USERNAME_RULE } from './authForms';

describe('sign-in form rules', () => {
  it('accepts a 6-digit code or a recovery code, ignoring spaces, dashes and case', () => {
    expect(normalizeSecondFactor('123 456', false)).toBe('123456');
    expect(normalizeSecondFactor('12345', false)).toBeNull();
    expect(normalizeSecondFactor('ABCDE-fghij 12345-67890', true)).toBe('abcdefghij1234567890');
    expect(normalizeSecondFactor('abcde-fghij', true)).toBeNull();
  });

  it('measures passwords by length, with no composition rules', () => {
    expect(passwordProblem('short')).toMatch(/15/);
    expect(passwordProblem('a'.repeat(15))).toBeNull();
    expect(passwordProblem('é'.repeat(513))).toMatch(/1024 bytes/);
  });

  it('checks usernames like the server', () => {
    expect(USERNAME_RULE.test('kestrel_01')).toBe(true);
    expect(USERNAME_RULE.test('Kestrel')).toBe(false);
    expect(USERNAME_RULE.test('ab')).toBe(false);
  });

  it('only accepts a plain hex accent from the server', () => {
    expect(safeAccent('#1a2B3c')).toBe('#1a2B3c');
    expect(safeAccent('red; background:url(x)')).toBeNull();
    expect(safeAccent(null)).toBeNull();
  });

  it('describes problems by code, falling back to the server message', () => {
    expect(describeProblem({ code: 'invalid_credentials', message: 'x' }, 'a.example')).toBe('Invalid username or password.');
    expect(describeProblem({ code: 'rate_limited', message: 'x' }, 'a.example')).toMatch(/Wait a minute/);
    expect(describeProblem({ code: 'network', message: '' }, 'a.example')).toMatch(/Could not reach a.example/);
    expect(describeProblem({ code: 'address_banned', message: 'Not from your network' }, 'a.example')).toBe('Not from your network');
  });
});
