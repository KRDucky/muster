// Shared setup for both pages: fonts and icons, bundled so nothing loads from the network.
import '@fontsource/geist/400.css';
import '@fontsource/geist/500.css';
import '@fontsource/geist/600.css';
import '@fontsource/geist/700.css';
import '@fontsource/geist-mono/400.css';
import '@fontsource/geist-mono/500.css';
import '@fontsource/geist-mono/600.css';
import { icons } from 'lucide';

// <mu-icon name="material_name"> renders a Lucide icon; it reads window.lucide.icons.
window.lucide = { icons };
