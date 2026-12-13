interface EmptyStateProps { title: string; description: string; }
export default function EmptyState({ title, description }: EmptyStateProps) {
  return <div className="empty-state" role="status"><h3 className="font-semibold mb-2">{title}</h3><p className="text-sm text-muted">{description}</p></div>;
}
