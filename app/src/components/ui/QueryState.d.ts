import { Component, type ErrorInfo, type ReactNode } from 'react';
import type { UseQueryResult } from '@tanstack/react-query';
/** Loading / error / empty handling for any TanStack query. Keeps panels free of boilerplate. */
export declare function QueryState<T>({ query, empty, isEmpty, children }: {
    query: UseQueryResult<T>;
    empty?: {
        title: string;
        body: string;
        action?: ReactNode;
    };
    isEmpty?: (d: T) => boolean;
    children: (data: T) => ReactNode;
}): import("react").JSX.Element;
export declare function StateMessage({ icon, title, body, action }: {
    icon?: ReactNode;
    title: string;
    body: string;
    action?: ReactNode;
}): import("react").JSX.Element;
export declare function Skeleton({ rows }: {
    rows?: number;
}): import("react").JSX.Element;
/** Contains a crashing panel so the rest of the workspace (and any voice session) keeps running. */
export declare class PanelErrorBoundary extends Component<{
    children: ReactNode;
}, {
    error: Error | null;
}> {
    state: {
        error: Error | null;
    };
    static getDerivedStateFromError(error: Error): {
        error: Error;
    };
    componentDidCatch(error: Error, info: ErrorInfo): void;
    render(): string | number | bigint | boolean | import("react").JSX.Element | Iterable<ReactNode> | Promise<string | number | bigint | boolean | Iterable<ReactNode> | import("react").ReactElement<unknown, string | import("react").JSXElementConstructor<any>> | import("react").ReactPortal | null | undefined> | null | undefined;
}
