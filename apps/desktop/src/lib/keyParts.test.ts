import { expect, test } from 'vitest';
import { keyParts } from './keyParts';

const of = (text: string, kind: 'name' | 'fact', sender = '') =>
  keyParts(text, sender)
    .filter((p) => p.kind === kind)
    .map((p) => p.text);

test('names_stand_out_but_not_the_first_word_of_a_sentence', () => {
  const text = 'The Harbour Crew wrote that Ada Berg was chosen for the tour to Oslo. They ask for a reply.';
  expect(of(text, 'name')).toEqual(['Harbour Crew', 'Ada Berg', 'Oslo']);
  expect(of('Fjordline wrote about a trip.', 'name')).toEqual([]);
  expect(of('Fjordline wrote about a trip.', 'name', 'Fjordline AS')).toEqual(['Fjordline']);
});

test('dates_times_and_amounts_are_facts', () => {
  const text = 'He wants 1,250.50 € by 25 March 2026 at 07:45, or 10% less for 2 people.';
  expect(of(text, 'fact')).toEqual(['1,250.50 €', '25 March 2026', '07:45', '10%', '2']);
  expect(of('Toplantı 3 Ocak 2027 saat 14.30’da, ücret 400 TL.', 'fact')).toEqual(['3 Ocak 2027', '14.30', '400 TL']);
  expect(of('It comes every 7th day, 10km from here.', 'fact')).toEqual(['7th', '10km']);
});

test('no_text_is_lost_or_changed', () => {
  for (const text of ['', 'x', 'A <b>B</b> & C 5.', 'İki kişi İzmir’e gidiyor. Şule 3 gün kalacak.', '  1 \n 2  ']) {
    expect(
      keyParts(text)
        .map((p) => p.text)
        .join(''),
    ).toBe(text);
  }
});

test('a_language_with_capital_nouns_is_not_full_of_names', () => {
  const text = 'Er bittet um Antwort zur Rechnung und Lieferung der Bestellung bis Freitag, 5 Mai.';
  expect(of(text, 'name')).toEqual([]);
  expect(of(text, 'fact')).toEqual(['5 Mai']);
});
