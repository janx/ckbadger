'use client';

import { ReactNode } from 'react';
import { cn } from '@/lib/utils';
import { heldWhole } from '@/components/ui/units';

interface BadgeProps {
  children: ReactNode;
  variant?: 'green' | 'gold' | 'blue' | 'purple' | 'red' | 'gray' | 'neutral';
  className?: string;
}

export function Badge({ children, variant = 'gray', className }: BadgeProps) {
  const variantClasses = {
    green: 'bg-positive/10 text-positive border-positive/20',
    gold: 'bg-warning/10 text-warning border-warning/20',
    blue: 'bg-info/10 text-info border-info/20',
    purple: 'bg-info/10 text-info-bright border-info/20',
    red: 'bg-negative/10 text-negative border-negative/20',
    gray: 'bg-base-elevated text-text-dim border-base-border',
    neutral: 'bg-base-elevated/70 text-text border-base-border',
  };

  return (
    <span
      className={cn(
        'text-small inline-flex items-center border px-2 py-0.5 font-mono',
        variantClasses[variant],
        className
      )}
    >
      {children}
    </span>
  );
}

// short and never broken inside: a closing mark is held to it whole (lane C6's second fix round, T2)
heldWhole(Badge);
