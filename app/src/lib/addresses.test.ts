import { describe, expect, it } from 'vitest';
import { describeUserAgent, maskAddress } from './addresses';

describe('maskAddress', () => {
  it.each([
    ['203.0.113.7', '203.0.•••.•••'],
    ['2001:db8:85a3::8a2e:370:7334', '2001:db8:••••:••••'],
    ['2001:DB8::1', '2001:db8:••••:••••'],
    ['::1', '0:0:••••:••••'],
    ['fe80::1%eth0', 'fe80:0:••••:••••'],
    ['[2001:db8::1]', '2001:db8:••••:••••'],
    ['::ffff:198.51.100.4', '198.51.•••.•••'],
    ['::ffff:c633:6404', '198.51.•••.•••'],
  ])('masks %s', (input, masked) => {
    expect(maskAddress(input)).toBe(masked);
  });

  it.each([null, undefined, '', 'not an address', '300.1.1.1', '1.2.3', '1::2::3', '1:2:3:4:5:6:7:8:9', '<b>1.2.3.4</b>'])(
    'returns null for %s',
    (input) => {
      expect(maskAddress(input)).toBeNull();
    },
  );

  it('never returns the hidden octets', () => {
    expect(maskAddress('192.168.44.201')).not.toMatch(/44|201/);
    expect(maskAddress('2001:db8:aaaa:bbbb::1')).not.toMatch(/aaaa|bbbb/);
  });
});

describe('describeUserAgent', () => {
  it.each([
    ['Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0', 'Firefox on Linux', 'linux'],
    ['Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36', 'Chrome on Windows', 'windows'],
    ['Mozilla/5.0 (Windows NT 10.0) AppleWebKit/537.36 Chrome/140.0 Safari/537.36 Edg/140.0', 'Edge on Windows', 'windows'],
    ['Mozilla/5.0 (Macintosh; Intel Mac OS X 15_1) AppleWebKit/605.1.15 Version/18.1 Safari/605.1.15', 'Safari on macOS', 'macos'],
    ['muster-cli/0.1', 'Unknown device', 'unknown'],
  ])('%s', (ua, name, platform) => {
    expect(describeUserAgent(ua)).toEqual({ name, platform });
  });

  it('handles a missing user agent', () => {
    expect(describeUserAgent(null)).toEqual({ name: 'Unknown device', platform: 'unknown' });
  });
});
