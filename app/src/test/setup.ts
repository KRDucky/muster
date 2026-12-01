import '@testing-library/jest-dom/vitest';
import { initContainer } from '@/services/container';

// Every test runs against the mock services and browser bridge.
await initContainer();
