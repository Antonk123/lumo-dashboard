export function storageSpace(free: number, total: number, limit: number): {
  percent: number;
  low: boolean;
  display: string;
};
