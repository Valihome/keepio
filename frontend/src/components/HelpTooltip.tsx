import React, { useEffect, useRef, useState } from 'react';
import { HelpCircle } from 'lucide-react';
import { useI18n } from '../i18n/I18nProvider';

interface HelpTooltipProps {
  text: string;
  helpTopicId?: string;
  onOpenHelp?: (topicId?: string) => void;
}

export const HelpTooltip: React.FC<HelpTooltipProps> = ({ text, helpTopicId, onOpenHelp }) => {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const containerRef = useRef<HTMLSpanElement>(null);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: MouseEvent) => {
      if (containerRef.current && !containerRef.current.contains(event.target as Node)) {
        setOpen(false);
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setOpen(false);
    };
    document.addEventListener('mousedown', onPointerDown);
    document.addEventListener('keydown', onKeyDown);
    return () => {
      document.removeEventListener('mousedown', onPointerDown);
      document.removeEventListener('keydown', onKeyDown);
    };
  }, [open]);

  return (
    <span ref={containerRef} className="relative inline-flex items-center">
      <button
        type="button"
        onClick={(e) => {
          e.preventDefault();
          e.stopPropagation();
          setOpen((prev) => !prev);
        }}
        onMouseEnter={() => setOpen(true)}
        aria-label={t('common.openHelp')}
        className="inline-flex h-4 w-4 items-center justify-center rounded-full transition-colors"
        style={{
          color: open ? 'var(--accent-primary)' : 'var(--text-tertiary)',
        }}
      >
        <HelpCircle className="h-3.5 w-3.5" />
      </button>

      {open && (
        <div
          role="tooltip"
          onMouseLeave={() => setOpen(false)}
          className="surface-elevated absolute bottom-full left-1/2 z-50 mb-2 w-72 -translate-x-1/2 p-3 text-left text-xs leading-relaxed"
          style={{ color: 'var(--text-primary)' }}
        >
          <p className="m-0">{text}</p>
          {onOpenHelp && (
            <button
              type="button"
              onClick={() => {
                setOpen(false);
                onOpenHelp(helpTopicId);
              }}
              className="mt-2 inline-flex items-center text-[11px] font-medium hover:underline"
              style={{ color: 'var(--accent-primary)' }}
            >
              {t('common.openHelp')} →
            </button>
          )}
        </div>
      )}
    </span>
  );
};
