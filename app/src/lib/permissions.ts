/** Whether a permission set (from `getMyPermissions`) holds `name`; `'*'` is the owner's. */
export const can = (perms: readonly string[] | undefined, name: string): boolean => !!perms && (perms.includes('*') || perms.includes(name));
