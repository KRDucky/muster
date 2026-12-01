import type { ConnectionState } from '@/services/types';
export declare function useConnection(): ConnectionState;
export declare function ConnectionBanner(): import("react").JSX.Element | null;
/** Persistent voice + media bar. Present in every workspace; owns no session state itself. */
export declare function VoiceBar(): import("react").JSX.Element;
export declare function Toasts(): import("react").JSX.Element;
/** Session-level picture-in-picture: survives closing the call or player panel. */
export declare function PictureInPicture(): import("react").JSX.Element | null;
