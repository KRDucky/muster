import { type ButtonHTMLAttributes, type ReactNode } from 'react';
import type { LucideIcon } from 'lucide-react';
import type { Presence } from '@/types/models';
export declare const Button: import("react").ForwardRefExoticComponent<ButtonHTMLAttributes<HTMLButtonElement> & {
    variant?: 'primary' | 'danger' | 'ghost';
    icon?: LucideIcon;
} & import("react").RefAttributes<HTMLButtonElement>>;
type IconBtnProps = ButtonHTMLAttributes<HTMLButtonElement> & {
    icon: LucideIcon;
    label: string;
    pressed?: boolean;
    tone?: 'danger';
    shortcut?: string;
};
/** Icon-only button. `label` is mandatory: it is the accessible name and the tooltip. */
export declare function IconButton({ icon: Icon, label, pressed, tone, shortcut, ...rest }: IconBtnProps): import("react").JSX.Element;
export declare const avatarColor: (seed: string) => string;
export declare function Avatar({ name, size, presence, speaking }: {
    name: string;
    size?: number;
    presence?: Presence;
    speaking?: boolean;
}): import("react").JSX.Element;
export declare function Section({ label, note, children }: {
    label: string;
    note?: string;
    children: ReactNode;
}): import("react").JSX.Element;
interface RowProps {
    title: ReactNode;
    sub?: ReactNode;
    meta?: ReactNode;
    leading?: ReactNode;
    trailing?: ReactNode;
    selected?: boolean;
    onClick?: () => void;
    indent?: number;
}
/** The list row used by every list-style panel. Actions in `trailing` must stop propagation. */
export declare function Row({ title, sub, meta, leading, trailing, selected, onClick, indent }: RowProps): import("react").JSX.Element;
export declare function Segmented<T extends string>({ value, options, onChange, label }: {
    value: T;
    options: {
        value: T;
        label: string;
    }[];
    onChange: (v: T) => void;
    label: string;
}): import("react").JSX.Element;
export declare function Chip({ pressed, onClick, children }: {
    pressed?: boolean;
    onClick: () => void;
    children: ReactNode;
}): import("react").JSX.Element;
export {};
