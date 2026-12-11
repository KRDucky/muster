import { render, screen } from '@testing-library/react';
import type { UseQueryResult } from '@tanstack/react-query';
import { describe, expect, it } from 'vitest';
import { ApiError } from '@/services/http/client';
import { QueryState } from './QueryState';

const failed = (error: Error) => ({ isPending: false, isError: true, error, refetch: () => {} }) as unknown as UseQueryResult<string>;

describe('QueryState errors', () => {
  it('says an area is not available yet, with nothing to retry', () => {
    render(<QueryState query={failed(new ApiError('not_available', 'Not available on this server yet.'))}>{(d) => d}</QueryState>);
    expect(screen.getByText('Not available on this server yet')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /try again/i })).not.toBeInTheDocument();
  });

  it('offers a retry for any other failure', () => {
    render(<QueryState query={failed(new ApiError('network', 'Could not reach a.example.'))}>{(d) => d}</QueryState>);
    expect(screen.getByText('Could not load this')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /try again/i })).toBeInTheDocument();
  });
});
