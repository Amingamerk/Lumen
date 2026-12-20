import { render, screen } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import mark from '../../../src-tauri/icons/lumen-icon-small.svg?raw';
import logo from '../assets/lumen-logo.svg?raw';
import BrandMark from './BrandMark.svelte';

const image = () => screen.getByRole('img', { name: 'Lumen' });
const shapes = (root: ParentNode) =>
  [...root.querySelectorAll('path')].map((path) => path.getAttribute('d'));
const colours = (root: ParentNode) =>
  [...root.querySelectorAll('stop')].map((stop) => stop.getAttribute('stop-color'));
const parse = (svg: string) => new DOMParser().parseFromString(svg, 'image/svg+xml');

describe('BrandMark', () => {
  it.each([
    ['wordmark', false, logo, ['120', '40']],
    ['square mark', true, mark, ['32', '32']],
  ])('draws the %s inline, as in its artwork', (_, compact, artwork, size) => {
    render(BrandMark, { compact });

    expect(image().tagName).toBe('svg');
    expect(shapes(image())).toEqual(shapes(parse(artwork)));
    expect(colours(image())).toEqual(colours(parse(artwork)));
    expect([image().getAttribute('width'), image().getAttribute('height')]).toEqual(size);
  });

  it('gives each copy its own gradient', () => {
    render(BrandMark);
    render(BrandMark);

    const ids = [...document.querySelectorAll('linearGradient')].map((gradient) => gradient.id);
    expect(new Set(ids).size).toBe(2);
  });
});
