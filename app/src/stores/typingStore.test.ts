import { describe, expect, it } from 'vitest';
import { useTyping } from './typingStore';

describe('typing indicators', () => {
  it('shows a member typing for 10 seconds', () => {
    const { started, stopped, typingIn } = useTyping.getState();
    started('c', 'u', 0);
    expect(typingIn('c', 9_999)).toEqual(['u']);
    expect(typingIn('c', 10_000)).toEqual([]);
    started('c', 'u', 20_000);
    stopped('c', 'u');
    expect(useTyping.getState().typingIn('c', 20_001)).toEqual([]);
  });

  it('forgets indicators once they expire, and channels left with none', () => {
    useTyping.setState({ byChannel: {} });
    const { started, prune } = useTyping.getState();
    started('c', 'u', 0);
    started('c', 'v', 5_000);
    started('d', 'w', 0);
    prune(10_000);
    expect(useTyping.getState().byChannel).toEqual({ c: { v: 5_000 } });
    prune(15_000);
    expect(useTyping.getState().byChannel).toEqual({});
  });
});
