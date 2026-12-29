export interface Todo {
  id: number;
  title: string;
  completed: boolean;
  priority: string;
}

export interface TodoStats {
  total: number;
  completed: number;
  active: number;
}
