import { expect, test } from 'vitest';
import { fileKind } from './fileKind';

test('the_last_ending_decides', () => {
  expect(fileKind('Invoice 12.PDF')).toEqual({ label: 'PDF', kind: 'pdf' });
  expect(fileKind('photo.jpg.exe')).toEqual({ label: 'EXE', kind: 'other' });
  expect(fileKind('budget.v2.xlsx')).toEqual({ label: 'XLSX', kind: 'sheet' });
});

test('a_name_without_an_ending_is_a_file', () => {
  for (const name of ['', 'README', '.pdf', 'a.', 'mail from a. person', 'x.verylong'])
    expect(fileKind(name)).toEqual({ label: 'FILE', kind: 'other' });
});
