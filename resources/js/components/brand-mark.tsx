/**
 * Crisp 16-bit pixelated brand mark and illustration components.
 *
 * Every asset under `/brand/` is generated on a pixel grid and upscaled with
 * nearest-neighbour filtering; `.tu-pixelated` preserves those razor-sharp edges
 * across browsers and DPI settings.
 */

const MARK_SIZES = {
    xs: 20,
    sm: 28,
    md: 36,
    lg: 48,
} as const;

export interface BrandMarkProps {
    readonly size?: keyof typeof MARK_SIZES;
    readonly className?: string;
}

export function BrandMark({ size = 'sm', className }: BrandMarkProps): React.JSX.Element {
    const px = MARK_SIZES[size];
    return (
        <img
            src="/brand/logo-mark.png"
            alt=""
            aria-hidden="true"
            width={px}
            height={px}
            decoding="async"
            className={['tu-pixelated shrink-0 select-none', className].filter(Boolean).join(' ')}
        />
    );
}

export type PixelArtworkKind = 'hero-relay' | 'empty-vault' | 'error-signal';

export interface PixelArtworkProps {
    readonly kind: PixelArtworkKind;
    readonly alt: string;
    readonly size?: number;
    readonly className?: string;
    readonly decorative?: boolean;
}

export function PixelArtwork({
    kind,
    alt,
    size = 96,
    className,
    decorative = false,
}: PixelArtworkProps): React.JSX.Element {
    return (
        <img
            src={`/brand/${kind}.png`}
            alt={decorative ? '' : alt}
            aria-hidden={decorative || undefined}
            width={size}
            height={size}
            decoding="async"
            className={['tu-pixelated shrink-0 select-none', className].filter(Boolean).join(' ')}
        />
    );
}
