import apiClient from './client';
import type { OverviewResponse } from './types';

export const overviewApi = {
  async getHealth(): Promise<OverviewResponse['health']> {
    return (await apiClient.get<OverviewResponse['health']>('/health')).data;
  },
  async getOverview(): Promise<OverviewResponse> {
    const response = await apiClient.get<OverviewResponse>('/overview');
    return response.data;
  },
};
