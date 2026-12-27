const BASE_URL = '/api';
const MAX_RETRIES = 2;

export function oldFetch(url) {
  return window.fetch(url);
}

export async function getJson(path, attempt = 0) {
  const response = await fetch(BASE_URL + path);
  if (response.status >= 500 && attempt < MAX_RETRIES)
    return getJson(path, attempt + 1);
  return response.json();
}
