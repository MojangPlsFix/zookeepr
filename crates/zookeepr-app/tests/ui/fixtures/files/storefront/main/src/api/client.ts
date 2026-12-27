const BASE_URL = '/api';

export async function getJson(path) {
  const response = await fetch(BASE_URL + path);
  return response.json();
}

export function oldFetch(url) {
  return window.fetch(url);
}
