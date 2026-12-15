# Atlas keluarga — tiga cara membaca sisi yang sama.
graf keluarga {
  ibu -> budi
  ibu -> citra
  budi -> dewi
  citra -> eka
  dewi -> eka
}

cetak "anak dari ibu:"
jelajahi dari ibu kedalaman 1 {
  cetak simpul
}

cetak "dua langkah dari ibu:"
jelajahi dari ibu kedalaman 2 {
  cetak simpul
}

cetak "rute dari ibu ke eka:"
jalur dari ibu ke eka {
  cetak jalur
}
