import { afterEach, describe, expect, it, vi } from 'vitest';
import { initContainer, servicesForMode } from './container';

const capabilities = {
  software: 'muster',
  version: '0.1.0',
  instanceId: 'instance-1',
  apiVersions: ['v99', 'v1'],
  features: ['communities', 'future.feature'],
  instance: { name: 'Test Server', description: '', accentColor: null },
  registration: 'invite',
  signIn: { keys: true, steam: false },
};

afterEach(() => {
  vi.restoreAllMocks();
});

describe('desktop HTTP transport', () => {
  it('probes through the Rust http_request command instead of webview fetch', async () => {
    const fetchSpy = vi
      .spyOn(globalThis, 'fetch')
      .mockRejectedValue(new TypeError('webview fetch'));
    const invoke = vi.fn(async (command: string, args?: Record<string, unknown>) => {
      expect(command).toBe('http_request');
      const request = isRecord(args?.request) ? args.request : {};
      expect(request.method).toBe('GET');
      expect(request.url).toBe('http://localhost:1234/api/capabilities');
      expect(request.body).toBeUndefined();
      expect(request.id).toMatch(/^[0-9a-f-]{1,64}$/i);
      return {
        status: 200,
        headers: [['content-type', 'application/json']],
        bodyBase64: btoa(JSON.stringify(capabilities)),
      };
    });

    const { discovery } = servicesForMode('http', true, invoke);
    await expect(discovery.probe('http://localhost:1234')).resolves.toEqual({
      kind: 'ok',
      host: 'http://localhost:1234',
      name: 'Test Server',
      version: '0.1.0',
      registration: 'invite',
    });
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(initContainer.toString()).toContain('servicesForMode');
  });
});

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

describe('desktop link opens', () => {
  it('reveals bug: a link the system browser could not open shows nothing', async () => {
    const { watchLinkFailures } = await import('./container');
    const handlers: Record<string, () => void> = {};
    const toast = vi.fn();
    await watchLinkFailures(async (event, handler) => { handlers[event] = handler as () => void; return () => {}; }, toast);
    handlers['desktop-link-open-failed']?.();
    expect(toast).toHaveBeenCalledWith("Couldn't open the link in your browser.");
  });
});

describe('container init', () => {
  afterEach(() => {
    vi.doUnmock('@tauri-apps/api/event');
    vi.doUnmock('@tauri-apps/api/core');
    vi.doUnmock('./desktop/tauriBridge');
    vi.resetModules();
  });

  it('reveals bug: two concurrent inits register the link-failure listener twice', async () => {
    vi.resetModules();
    const listen = vi.fn(async (_event: string) => () => {});
    vi.doMock('@tauri-apps/api/event', () => ({ listen }));
    vi.doMock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
    vi.doMock('./desktop/tauriBridge', async () => {
      const { browserBridge } = await import('./desktop/browserBridge');
      return { isTauri: () => true, createTauriBridge: async () => browserBridge };
    });
    const { initContainer: init } = await import('./container');
    const [first, second] = await Promise.all([init(), init()]);
    expect(second).toBe(first);
    expect(listen.mock.calls.filter(([event]) => event === 'desktop-link-open-failed')).toHaveLength(1);
  });

  it('reveals bug: a retry after a failed start registers the link-failure listener again', async () => {
    vi.resetModules();
    const listen = vi.fn(async (_event: string) => () => {});
    vi.doMock('@tauri-apps/api/event', () => ({ listen }));
    vi.doMock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
    let fail = true;
    vi.doMock('./desktop/tauriBridge', async () => {
      const { browserBridge } = await import('./desktop/browserBridge');
      return { isTauri: () => true, createTauriBridge: async () => { if (fail) throw new Error('no window'); return browserBridge; } };
    });
    const { initContainer: init } = await import('./container');
    await expect(init()).rejects.toThrow('no window');
    fail = false;
    await init();
    expect(listen.mock.calls.filter(([event]) => event === 'desktop-link-open-failed')).toHaveLength(1);
  });

  it('reveals bug: a failed link-failure subscription is an unhandled rejection', async () => {
    vi.resetModules();
    const listen = vi.fn(async (event: string) => { if (event === 'desktop-link-open-failed') throw new Error('no events'); return () => {}; });
    vi.doMock('@tauri-apps/api/event', () => ({ listen }));
    vi.doMock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
    vi.doMock('./desktop/tauriBridge', async () => {
      const { browserBridge } = await import('./desktop/browserBridge');
      return { isTauri: () => true, createTauriBridge: async () => browserBridge };
    });
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    try {
      const { initContainer: init } = await import('./container');
      await init();
      // Vitest fails the run on an unhandled rejection; the failure is reported instead.
      await new Promise((r) => setTimeout(r, 0));
      expect(warn).toHaveBeenCalled();
    } finally {
      warn.mockRestore();
    }
  });
});
