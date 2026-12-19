import apiClient from './client';

export type CuratorField = 'provider' | 'protocol' | 'url' | 'model';

export interface CuratorSettings {
  overrides?: Partial<Record<CuratorField | 'key' | 'trust_semantic' | 'trust_simulate', boolean>>;
  provider: string | null;
  protocol: 'openai' | 'anthropic';
  url: string;
  model: string;
  key_configured: boolean;
  trust_semantic: boolean;
  trust_simulate: boolean;
}

export const curatorApi = {
  async get(): Promise<CuratorSettings> {
    return (await apiClient.get<CuratorSettings>('/settings/llm')).data;
  },
  async save(settings: Partial<Omit<CuratorSettings, 'key_configured' | 'overrides' | CuratorField>> & { provider?: string | null; protocol?: 'openai' | 'anthropic' | null; url?: string | null; model?: string | null; key?: string; clear_key?: boolean }): Promise<CuratorSettings> {
    return (await apiClient.put<CuratorSettings>('/settings/llm', settings)).data;
  },
  async test(): Promise<{ ok: boolean; latency_ms?: number; error?: string }> {
    return (await apiClient.post('/settings/llm/test', undefined, { timeout: 30000 })).data;
  },
};
