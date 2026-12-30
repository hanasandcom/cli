from calibrate_router import fit
import unittest


class Calibration(unittest.TestCase):
    def test_learns_only_from_training_labels(self):
        rows = [dict(id=i, split='train' if i < 25 else 'holdout',
                     score=.86 if i == 0 else .95, correct=i != 0) for i in range(50)]
        result = fit(rows)
        self.assertTrue(result['eligible'])
        self.assertGreater(result['minimum_probability'], .86)
        rows[-1]['correct'] = False
        self.assertFalse(fit(rows)['eligible'])
        self.assertEqual(fit(rows)['minimum_probability'], result['minimum_probability'])
        with self.assertRaises(ValueError):
            fit(rows + rows)
        self.assertFalse(fit([])['eligible'])


if __name__ == '__main__':
    unittest.main()
