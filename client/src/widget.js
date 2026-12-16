// Script-tag widget: `<script type="module" src=".../a/widget.js" data-field="detomate">`
// inside a form. Same engine as loader.js, always in widget mode.
import { autostart } from './loader.js';

autostart(import.meta.url, 'widget');
