import { mount } from 'svelte';
import App from './App.svelte';
import './app.css';
import { applyCss, palette } from './lib/theme.svelte';

// Apply the saved theme before the first paint, so there is no flash of the default colours.
applyCss(palette());

export default mount(App, { target: document.getElementById('app')! });
