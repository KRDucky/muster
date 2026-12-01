import { desktop } from '@/services/container';

/** Save a text file. Browser download today. TODO(tauri): add a bridge method using plugin-dialog + plugin-fs. */
export function downloadText(name: string, text: string, type: string) {
  if (desktop().isNative) console.info('Native save dialog not wired yet; using browser download');
  const a = document.createElement('a');
  a.href = URL.createObjectURL(new Blob([text], { type }));
  a.download = name;
  a.click();
  URL.revokeObjectURL(a.href);
}
