import { describe, expect, it } from 'vitest';
import { createMockServices } from './mockServices';

describe('mock messaging', () => {
  it('searches newest first, like the server', async () => {
    const { messaging } = createMockServices();
    const first = await messaging.send('mock-search', 'zebra one');
    const second = await messaging.send('mock-search', 'zebra two');
    expect((await messaging.search('mock-search', 'zebra')).map((m) => m.id)).toEqual([second.id, first.id]);
  });
});
